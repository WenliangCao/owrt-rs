//! Bounded gettext-style integer expressions from LMO entry zero. The
//! catalogue never receives a JS/Ucode evaluation environment.
const MAX_RULE: usize = 512;
const MAX_DEPTH: usize = 48;

pub(super) struct Rule(Expr);

enum Expr {
    Count,
    Number(i32),
    Not(Box<Self>),
    Binary(Op, Box<Self>, Box<Self>),
    If(Box<Self>, Box<Self>, Box<Self>),
}

#[derive(Clone, Copy)]
enum Op {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

impl Expr {
    fn evaluate(&self, n: i32, depth: usize) -> Option<i32> {
        if depth == MAX_DEPTH {
            return None;
        }
        let eval = |node: &Self| node.evaluate(n, depth + 1);
        match self {
            Self::Count => Some(n),
            Self::Number(value) => Some(*value),
            Self::Not(value) => Some(i32::from(eval(value)? == 0)),
            Self::If(cond, yes, no) => {
                if eval(cond)? != 0 {
                    eval(yes)
                } else {
                    eval(no)
                }
            }
            Self::Binary(operator, lhs, rhs) => {
                let left = eval(lhs)?;
                match operator {
                    Op::Or if left != 0 => return Some(1),
                    Op::And if left == 0 => return Some(0),
                    _ => {}
                }
                let right = eval(rhs)?;
                match operator {
                    Op::Or | Op::And => Some(i32::from(right != 0)),
                    Op::Eq => Some(i32::from(left == right)),
                    Op::Ne => Some(i32::from(left != right)),
                    Op::Lt => Some(i32::from(left < right)),
                    Op::Le => Some(i32::from(left <= right)),
                    Op::Gt => Some(i32::from(left > right)),
                    Op::Ge => Some(i32::from(left >= right)),
                    Op::Add => left.checked_add(right),
                    Op::Sub => left.checked_sub(right),
                    Op::Mul => left.checked_mul(right),
                    Op::Div => left.checked_div(right),
                    Op::Rem => left.checked_rem(right),
                }
            }
        }
    }
}

struct Parser<'a>(&'a str);

impl Parser<'_> {
    fn take(&mut self, token: &str) -> bool {
        self.0 = self.0.trim_ascii_start();
        if let Some(tail) = self.0.strip_prefix(token) {
            self.0 = tail;
            true
        } else {
            false
        }
    }

    fn prefix(&mut self, depth: usize) -> Option<Expr> {
        if depth == MAX_DEPTH {
            return None;
        }
        if self.take("!") {
            return Some(Expr::Not(Box::new(self.prefix(depth + 1)?)));
        }
        if self.take("(") {
            let item = self.expr(0, depth + 1)?;
            return self.take(")").then_some(item);
        }
        if self.take("n") {
            return Some(Expr::Count);
        }
        let len = self.0.bytes().take_while(u8::is_ascii_digit).count();
        let number = self.0.get(..len)?.parse().ok()?;
        self.0 = &self.0[len..];
        Some(Expr::Number(number))
    }

    fn binary(&mut self) -> Option<(&'static str, Op, u8)> {
        const OPERATORS: [(&str, Op, u8); 13] = [
            ("||", Op::Or, 1),
            ("&&", Op::And, 2),
            ("==", Op::Eq, 3),
            ("!=", Op::Ne, 3),
            ("<=", Op::Le, 4),
            (">=", Op::Ge, 4),
            ("<", Op::Lt, 4),
            (">", Op::Gt, 4),
            ("+", Op::Add, 5),
            ("-", Op::Sub, 5),
            ("*", Op::Mul, 6),
            ("/", Op::Div, 6),
            ("%", Op::Rem, 6),
        ];
        self.0 = self.0.trim_ascii_start();
        OPERATORS
            .into_iter()
            .find(|&(token, _, _)| self.0.starts_with(token))
    }

    fn expr(&mut self, min: u8, depth: usize) -> Option<Expr> {
        let mut lhs = self.prefix(depth)?;
        while let Some((token, op, precedence)) = self.binary() {
            if precedence < min {
                break;
            }
            self.0 = &self.0[token.len()..];
            let rhs = self.expr(precedence + 1, depth + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        if min == 0 && self.take("?") {
            let yes = self.expr(0, depth + 1)?;
            if !self.take(":") {
                return None;
            }
            let no = self.expr(0, depth + 1)?;
            return Some(Expr::If(Box::new(lhs), Box::new(yes), Box::new(no)));
        }
        Some(lhs)
    }
}

impl Rule {
    pub(super) fn parse(text: &str) -> Option<Self> {
        if text.len() > MAX_RULE {
            return None;
        }
        let (_, expression) = text.split_once("plural=")?;
        let expression = expression.split([';', '\n', '\0']).next()?;
        let mut parser = Parser(expression);
        let expr = parser.expr(0, 0)?;
        parser.0.trim_ascii().is_empty().then_some(Self(expr))
    }

    pub(super) fn index(&self, count: usize) -> Option<u8> {
        let index = self.0.evaluate(count.try_into().ok()?, 0)?;
        if (0..100).contains(&index) {
            Some(index as u8)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_stock_and_v041_counts_across_five_locale_rules() {
        let counts = [0, 1, 2, 3, 4, 5, 11, 21, 23, 100];
        for (text, expected) in [
            ("nplurals=2; plural=n != 1;", [1, 0, 1, 1, 1, 1, 1, 1, 1, 1]),
            ("nplurals=2; plural=n > 1;", [0, 0, 1, 1, 1, 1, 1, 1, 1, 1]),
            (
                "nplurals=3; plural=n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<12 || n%100>14) ? 1 : 2;",
                [2, 0, 1, 1, 1, 2, 2, 0, 1, 2],
            ),
            (
                "nplurals=6; plural=n==0 ? 0 : n==1 ? 1 : n==2 ? 2 : n%100>=3 && n%100<=10 ? 3 : n%100>=11 && n%100<=99 ? 4 : 5;",
                [0, 1, 2, 3, 3, 3, 4, 4, 4, 5],
            ),
            ("nplurals=1; plural=0;", [0; 10]),
        ] {
            let rule = Rule::parse(text).unwrap();
            assert_eq!(counts.map(|n| rule.index(n)), expected.map(Some));
        }
    }

    #[test]
    fn expressions_are_bounded_and_do_not_evaluate_unused_branches() {
        let value = |rule: &str| Rule::parse(rule).and_then(|rule| rule.index(0));
        assert_eq!(value("plural=0 && (1 / n);"), Some(0));
        assert_eq!(value("plural=1 || (1 / n);"), Some(1));
        assert_eq!(value("plural=n ? 1 / 0 : !n + 4 * 3 / 2 - 1;"), Some(6));
        for malformed in [
            "plural=1 / 0;",
            "plural=1 +;",
            "plural=3 ? 1;",
            "plural=100;",
            "plural=2147483647 + 1;",
            "nplurals=2;",
        ] {
            assert_eq!(value(malformed), None);
        }
        assert_eq!(
            value(&format!("plural={}1{};", "(".repeat(80), ")".repeat(80))),
            None
        );
        assert_eq!(value(&format!("plural={};", "1 + ".repeat(200))), None);
    }
}
