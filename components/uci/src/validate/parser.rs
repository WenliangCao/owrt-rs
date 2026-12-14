//! Borrow the expression; a call owns a contiguous range of subsequent
//! terms. Skipping a short-circuited branch never visits its descendants.
use super::scalar::{Family, Scalar};
use super::{FileKind, Needs, Operator, Rule, Syntax, Term};
use owrt_platform::text::float_prefix;

// ubox reserves one of 32 slots for the implicit top-level OR and stops
// before filling the final slot. This also bounds both recursive walks.
pub(super) const LIMIT: usize = 30;

pub(super) fn space(b: u8) -> bool {
    b.is_ascii_whitespace() || b == 0x0b
}

fn trim_left(s: &[u8]) -> &[u8] {
    &s[s.iter().take_while(|&&b| space(b)).count()..]
}

fn operator(name: &[u8]) -> Result<Operator, Syntax> {
    use Family::*;
    use Operator::*;
    use Scalar::*;
    Ok(match name {
        b"or" => Or,
        b"and" => And,
        b"not" => Not,
        b"neg" => Neg,
        b"list" => List,
        b"min" => Test(Min),
        b"max" => Test(Max),
        b"range" => Test(Range),
        b"minlength" => Test(MinLength),
        b"maxlength" => Test(MaxLength),
        b"rangelength" => Test(RangeLength),
        b"integer" => Test(Integer),
        b"uinteger" => Test(Unsigned),
        b"float" => Test(Float),
        b"ufloat" => Test(UnsignedFloat),
        b"bool" => Test(Boolean),
        b"string" => Test(String),
        b"hexstring" => Test(Hex),
        b"ip4addr" => Test(Address(V4)),
        b"ip6addr" => Test(Address(V6)),
        b"ipaddr" => Test(Address(Either)),
        b"cidr4" => Test(Cidr(V4)),
        b"cidr6" => Test(Cidr(V6)),
        b"cidr" => Test(Cidr(Either)),
        b"netmask4" => Test(Netmask4),
        b"netmask6" => Test(Netmask6),
        b"ipmask4" => Test(IpMask(V4)),
        b"ipmask6" => Test(IpMask(V6)),
        b"ipmask" => Test(IpMask(Either)),
        b"port" => Test(Port),
        b"portrange" => Test(PortRange),
        b"macaddr" => Test(Mac),
        b"uciname" => Test(UciName),
        b"wpakey" => Test(WpaKey),
        b"wepkey" => Test(WepKey),
        b"hostname" => Test(Hostname),
        b"host" => Test(Host),
        b"network" => Test(Network),
        b"phonedigit" => Test(Phone),
        b"directory" => Path(FileKind::Directory),
        b"device" => Path(FileKind::Device),
        b"file" => Path(FileKind::Regular),
        b"regex" => Regex,
        b"uci" => Reference,
        _ => return Err(Syntax::Function),
    })
}

pub(super) fn compile(source: &[u8]) -> Result<Rule<'_>, Syntax> {
    if source.contains(&0) {
        return Err(Syntax::Nul);
    }
    let mut rule = Rule {
        terms: [Term::Number(0.0); LIMIT],
        len: 0,
        needs: Needs::default(),
    };
    rule.sequence(source, true)?;
    Ok(rule)
}

impl<'a> Rule<'a> {
    fn sequence(&mut self, input: &'a [u8], ends_at_eof: bool) -> Result<u8, Syntax> {
        // This is the libvalidate language, not a quoted CSV dialect:
        // backslash shields a delimiter; quotes alone do not. Incomplete
        // nested tails and empty fields contribute no expression.
        let mut start = 0;
        let mut count = 0;
        let mut depth = 0isize;
        let mut escaped = false;
        for (i, c) in input.iter().copied().chain([0]).enumerate() {
            if escaped {
                escaped = false;
                continue;
            }
            match c {
                b'\\' => escaped = true,
                b'(' => depth += 1,
                b')' => depth -= 1,
                b',' | 0 if depth <= 0 => {
                    if i > start {
                        self.expression(&input[start..i], c == 0 && ends_at_eof)?;
                        count += 1;
                    }
                    start = i + 1;
                }
                _ => {}
            }
        }
        Ok(count)
    }

    fn expression(&mut self, input: &'a [u8], ends_at_eof: bool) -> Result<(), Syntax> {
        if self.len == LIMIT {
            return Err(Syntax::TooLong);
        }
        let index = self.len;
        self.len += 1;
        let input = trim_left(input);
        let Some(&first) = input.first() else {
            // A whitespace-only atom before a comma or ')' is a bad
            // function label. Only a whitespace tail at NUL is EOF.
            return Err(if ends_at_eof {
                Syntax::End
            } else {
                Syntax::Function
            });
        };

        // Fast path: ordinary names need neither a C string nor a float parse.
        let special = input
            .get(..3)
            .is_some_and(|s| s.eq_ignore_ascii_case(b"inf") || s.eq_ignore_ascii_case(b"nan"));
        if special || first.is_ascii_digit() || matches!(first, b'.' | b'+' | b'-') {
            if let Some((number, end)) = float_prefix(input) {
                if !trim_left(&input[end..]).is_empty() {
                    return Err(Syntax::Separator);
                }
                self.terms[index] = Term::Number(number);
                return Ok(());
            }
        }

        if matches!(first, b'\'' | b'"') {
            let mut escaped = false;
            for (i, &c) in input.iter().enumerate().skip(1) {
                if escaped {
                    escaped = false;
                } else if c == b'\\' {
                    escaped = true;
                } else if c == first {
                    if !trim_left(&input[i + 1..]).is_empty() {
                        return Err(Syntax::Separator);
                    }
                    self.terms[index] = Term::Text(&input[1..i], first);
                    return Ok(());
                }
            }
            return Err(Syntax::Unterminated);
        }

        let n = input
            .iter()
            .take_while(|&&b| b.is_ascii_alphanumeric() || b == b'_')
            .count();
        let op = operator(&input[..n])?;
        match op {
            Operator::Path(_) | Operator::Regex => self.needs.system = true,
            Operator::Reference => self.needs.configuration = true,
            _ => {}
        }
        let tail = trim_left(&input[n..]);
        let trailing = tail.iter().rev().take_while(|&&b| space(b)).count();
        let tail = &tail[..tail.len() - trailing];
        let arity = match tail {
            [] => 0,
            [b'(', body @ .., _] => self.sequence(body, false)?,
            [b'('] => 0,
            _ => return Err(Syntax::Call),
        };
        self.terms[index] = Term::Call {
            op,
            arity,
            span: (self.len - index) as u8,
        };
        Ok(())
    }
}
