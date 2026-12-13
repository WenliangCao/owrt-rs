//! Python-compatible numbers and summary statistics for benchmark evidence.
//!
//! The published summaries keep Python's int/float distinction: `statistics`
//! returns an int median for an odd count of ints, an int mean when an int
//! mean is exact, and the original element for min/max.

use std::cmp::Ordering;

use serde_json::{json, Value};

use crate::util::{bail, ensure, Result};

/// A JSON number with Python's int/float distinction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    pub fn f(self) -> f64 {
        match self {
            Num::Int(value) => value as f64,
            Num::Float(value) => value,
        }
    }

    /// Order finite measurements without rounding the integer operand.
    pub fn compare(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a.cmp(&b),
            (Self::Float(a), Self::Float(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
            (Self::Int(i), Self::Float(f)) => int_float_order(i.into(), f),
            (Self::Float(f), Self::Int(i)) => int_float_order(i.into(), f).reverse(),
        }
    }

    /// Python `a + b`: int when both are ints and the result fits i64.
    pub fn add(self, other: Num) -> Num {
        match (self, other) {
            (Num::Int(a), Num::Int(b)) => a.checked_add(b).map_or_else(
                || Num::Float((i128::from(a) + i128::from(b)) as f64),
                Num::Int,
            ),
            _ => Num::Float(self.f() + other.f()),
        }
    }

    /// Python `a - b`: int when both are ints and the result fits i64.
    pub fn sub(self, other: Num) -> Num {
        match (self, other) {
            (Num::Int(a), Num::Int(b)) => a.checked_sub(b).map_or_else(
                || Num::Float((i128::from(a) - i128::from(b)) as f64),
                Num::Int,
            ),
            _ => Num::Float(self.f() - other.f()),
        }
    }

    pub fn value(self) -> Value {
        match self {
            Num::Int(value) => json!(value),
            Num::Float(value) => json!(value),
        }
    }
}

/// Arithmetic accepts signed 64-bit integers or floats, not booleans. Never
/// silently reclassify a larger JSON integer as an approximate measurement.
pub fn num(value: &Value) -> Result<Num> {
    if let Some(int) = value.as_i64() {
        return Ok(Num::Int(int));
    }
    ensure!(
        !value.is_u64(),
        "integer outside signed measurement range: {value}"
    );
    if let Some(float) = value.as_f64() {
        return Ok(Num::Float(float));
    }
    bail!("expected a number, found {value}")
}

pub fn f(value: &Value) -> Result<f64> {
    Ok(num(value)?.f())
}

/// Python `sum(...)` of numbers: int 0 when empty, int when all are ints.
pub fn sum_nums(values: impl IntoIterator<Item = Num>) -> Num {
    values.into_iter().fold(Num::Int(0), Num::add)
}

/// Python `math.isclose`.
pub fn isclose(a: f64, b: f64, rel: f64, abs: f64) -> bool {
    a == b
        || (a.is_finite()
            && b.is_finite()
            && (a - b).abs() <= (rel * a.abs().max(b.abs())).max(abs))
}

// Integers are at most 64 bits. Truncating a finite float to i128 leaves
// room on both sides, even when the cast saturates. Only a tie on the
// integer part needs the sign of the discarded fraction.
fn int_float_order(i: i128, f: f64) -> Ordering {
    i.cmp(&(f as i128))
        .then_with(|| 0.0_f64.partial_cmp(&f.fract()).unwrap_or(Ordering::Equal))
}

fn json_integer(x: &serde_json::Number) -> Option<i128> {
    x.as_i64()
        .map(i128::from)
        .or_else(|| x.as_u64().map(i128::from))
}

/// Python equality of decoded JSON: numbers compare by value across int and
/// float; objects compare without regard to key order.
pub fn py_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (json_integer(x), json_integer(y)) {
            (Some(x), Some(y)) => x == y,
            (Some(i), None) => y.as_f64().is_some_and(|f| int_float_order(i, f).is_eq()),
            (None, Some(i)) => x.as_f64().is_some_and(|f| int_float_order(i, f).is_eq()),
            (None, None) => x.as_f64() == y.as_f64(),
        },
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| py_eq(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| py_eq(v, w)))
        }
        _ => a == b,
    }
}

/// A double-double value (`hi + lo`, about 106 bits). Python's `statistics`
/// sums exactly with fractions; this approximation is not exact for arbitrary
/// exponent spreads or inputs whose intermediate squares overflow.
#[derive(Clone, Copy)]
struct Dd(f64, f64);

fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let sum = a + b;
    let b_virtual = sum - a;
    (sum, (a - (sum - b_virtual)) + (b - b_virtual))
}

fn normalize(hi: f64, lo: f64) -> Dd {
    let sum = hi + lo;
    Dd(sum, lo - (sum - hi))
}

impl Dd {
    fn sample(value: Num) -> Self {
        let hi = value.f();
        let lo = match value {
            Num::Int(i) => (i128::from(i) - hi as i128) as f64,
            Num::Float(_) => 0.0,
        };
        Dd(hi, lo)
    }

    fn add(self, other: Dd) -> Dd {
        let (sum, error) = two_sum(self.0, other.0);
        normalize(sum, error + self.1 + other.1)
    }

    fn neg(self) -> Dd {
        Dd(-self.0, -self.1)
    }

    fn mul(self, other: Dd) -> Dd {
        let product = self.0 * other.0;
        let error = self.0.mul_add(other.0, -product) + (self.0 * other.1 + self.1 * other.0);
        normalize(product, error)
    }

    fn div(self, divisor: f64) -> Dd {
        let first = self.0 / divisor;
        let product = first * divisor;
        let product_error = first.mul_add(divisor, -product);
        let (rest, error) = two_sum(self.0, -product);
        normalize(first, (rest + (error - product_error + self.1)) / divisor)
    }

    /// Square root rounded once, after one Newton step in double-double.
    fn sqrt(self) -> f64 {
        if self.0 <= 0.0 {
            return 0.0;
        }
        let root = self.0.sqrt();
        let square = root * root;
        let residual = (self.0 - square) - root.mul_add(root, -square) + self.1;
        root + residual / (2.0 * root)
    }
}

fn exact_mean(values: &[Num]) -> Dd {
    let total = values
        .iter()
        .fold(Dd(0.0, 0.0), |total, value| total.add(Dd::sample(*value)));
    total.div(values.len() as f64)
}

// Round a non-integral integer mean directly from its exact ratio. First
// scale it into [2^52, 2^53); on 32/64-bit hosts the scaled numerator is
// below 2^53 * count <= 2^117 when shifting left. Both shifts fit in u128.
fn fractional_mean(total: i128, count: i128) -> f64 {
    let n = total.unsigned_abs();
    let d = count as u128;
    let shorter = (n << n.leading_zeros()) < (d << d.leading_zeros());
    let exponent = d.leading_zeros() as i32 - n.leading_zeros() as i32 - i32::from(shorter);
    let shift = f64::MANTISSA_DIGITS as i32 - 1 - exponent;
    let (n, d) = if shift >= 0 {
        (n << shift, d)
    } else {
        (n, d << -shift)
    };
    let q = n / d;
    let twice_remainder = (n % d) * 2;
    let round_up = twice_remainder > d || (twice_remainder == d && q % 2 == 1);
    let rounded = (q + u128::from(round_up)) as f64 * 2.0_f64.powi(-shift);
    if total < 0 {
        -rounded
    } else {
        rounded
    }
}

// Even the longest addressable slice of i64s has an exact i128 sum.
// Preserve the integer quotient before converting to f64 for latency output.
fn integer_mean(total: i128, len: usize) -> Result<Num> {
    ensure!(len != 0, "mean requires at least one data point");
    let count = len as i128;
    Ok(if total % count == 0 {
        Num::Int((total / count) as i64)
    } else {
        Num::Float(fractional_mean(total, count))
    })
}

/// Native latency samples are already validated integers; no Num vector needed.
pub fn mean_samples(samples: &[i64]) -> Result<Num> {
    integer_mean(samples.iter().copied().map(i128::from).sum(), samples.len())
}

/// Python `statistics.mean`.
pub fn mean(values: &[Num]) -> Result<Num> {
    let total = values.iter().try_fold(0i128, |sum, value| match value {
        Num::Int(i) => Some(sum + i128::from(*i)),
        Num::Float(_) => None,
    });
    match total {
        Some(sum) => integer_mean(sum, values.len()),
        None => Ok(Num::Float(exact_mean(values).0)),
    }
}

fn sorted(values: &[Num]) -> Vec<Num> {
    let mut data = values.to_vec();
    data.sort_by(|a, b| a.compare(*b));
    data
}

/// Python `statistics.median`.
pub fn median(values: &[Num]) -> Result<Num> {
    ensure!(!values.is_empty(), "no median for empty data");
    let data = sorted(values);
    let n = data.len();
    Ok(if n % 2 == 1 {
        data[n / 2]
    } else {
        let sum = match (data[n / 2 - 1], data[n / 2]) {
            (Num::Int(a), Num::Int(b)) => (i128::from(a) + i128::from(b)) as f64,
            (a, b) => a.f() + b.f(),
        };
        Num::Float(sum / 2.0)
    })
}

/// Python `statistics.stdev` (sample standard deviation).
pub fn stdev(values: &[Num]) -> Result<f64> {
    ensure!(values.len() > 1, "stdev requires at least two data points");
    let centre = exact_mean(values).neg();
    let squares = values.iter().fold(Dd(0.0, 0.0), |total, value| {
        let deviation = Dd::sample(*value).add(centre);
        total.add(deviation.mul(deviation))
    });
    Ok(squares.div((values.len() - 1) as f64).sqrt())
}

/// Python `min()`/`max()`: the first extreme element.
fn extreme(values: &[Num], want: Ordering) -> Num {
    let mut best = values[0];
    for &value in &values[1..] {
        if value.compare(best) == want {
            best = value;
        }
    }
    best
}

/// `{"n", "median", "mean", "min", "max", "stdev"}` of finite values.
pub fn stats(values: &[Num]) -> Result<Value> {
    ensure!(
        !values.is_empty() && values.iter().all(|v| v.f().is_finite()),
        "statistics require finite values"
    );
    // serde_json maps non-finite floats to null. A finite input alone
    // does not rule out an overflow in the sum or squared deviations.
    let mean = mean(values)?;
    let median = median(values)?;
    let deviation = if values.len() > 1 {
        Num::Float(stdev(values)?)
    } else {
        Num::Int(0)
    };
    ensure!(
        mean.f().is_finite() && median.f().is_finite() && deviation.f().is_finite(),
        "non-finite summary statistic"
    );
    Ok(
        json!({"n": values.len(), "median": median.value(), "mean": mean.value(),
              "min": extreme(values, Ordering::Less).value(), "max": extreme(values, Ordering::Greater).value(),
              "stdev": deviation.value()}),
    )
}

/// Statistics of JSON numbers.
pub fn value_stats<'a>(values: impl IntoIterator<Item = &'a Value>) -> Result<Value> {
    let values: Vec<Num> = values.into_iter().map(num).collect::<Result<_>>()?;
    stats(&values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonfinite_intermediates_do_not_turn_into_null_metrics() {
        for pair in [[f64::MAX, f64::MAX], [f64::MAX, -f64::MAX]] {
            let result = stats(&pair.map(Num::Float));
            assert!(result.is_err(), "{result:?}");
        }
    }

    #[test]
    fn only_equal_infinities_are_close() {
        let close = |a, b| isclose(a, b, 1e-8, 1e-6);
        assert!(close(f64::INFINITY, f64::INFINITY));
        assert!(!close(f64::INFINITY, 1.0));
        assert!(!close(f64::INFINITY, f64::NEG_INFINITY));
        assert!(!close(f64::NAN, f64::NAN));
    }

    #[test]
    fn integer_equality_is_not_binary64_rounding() {
        let n = 1_i64 << 53;
        let x = json!(n);
        let y = json!(n as f64);
        let z = json!(n + 1);
        assert!(py_eq(&x, &y));
        assert!(!py_eq(&y, &z));
        assert!(!py_eq(&x, &z));
        assert!(!py_eq(
            &json!([{"x": u64::MAX}]),
            &json!([{"x": u64::MAX-1}])
        ));
        assert!(!py_eq(&json!(u64::MAX), &json!(u64::MAX as f64)));
        assert!(py_eq(&json!(1_u64 << 63), &json!((1_u64 << 63) as f64)));
        assert!(py_eq(&json!(0), &json!(-0.0)));
        assert!(!py_eq(&json!(0), &json!(-0.5)));
        assert!(num(&json!(u64::MAX)).is_err());
    }

    #[test]
    fn mixed_order_retains_first_equal_element_and_resolves_adjacent_integers() {
        use Num::{Float, Int};
        let n = 1_i64 << 53;
        let values = [
            Int(i64::MIN),
            Int(-n - 1),
            Float(-(n as f64)),
            Int(-n),
            Float(-1.5),
            Int(-1),
            Float(-0.5),
            Int(0),
            Float(-0.0),
            Float(0.5),
            Int(1),
            Float(1.5),
            Float(n as f64),
            Int(n),
            Int(n + 1),
            Int(i64::MAX),
            Float(-(i64::MIN as f64)),
        ];
        // This independently ordered lattice labels Python-equality classes.
        let ranks = [0, 1, 2, 2, 3, 4, 5, 6, 6, 7, 8, 9, 10, 10, 11, 12, 13];
        for (i, &a) in values.iter().enumerate() {
            for (j, &b) in values.iter().enumerate() {
                let (lo, hi) = if ranks[i] < ranks[j] { (a, b) } else { (b, a) };
                assert_eq!(py_eq(&a.value(), &b.value()), ranks[i] == ranks[j]);
                assert_eq!(
                    extreme(&[a, b], Ordering::Less),
                    if ranks[i] == ranks[j] { a } else { lo }
                );
                assert_eq!(
                    extreme(&[a, b], Ordering::Greater),
                    if ranks[i] == ranks[j] { a } else { hi }
                );
                for (k, &c) in values.iter().enumerate() {
                    let mut order = [i, j, k];
                    order.sort_by_key(|&index| ranks[index]);
                    assert_eq!(median(&[a, b, c]).unwrap(), values[order[1]]);
                }
            }
        }
    }

    #[test]
    fn native_and_generic_integer_means_round_the_ratio_once() {
        for (samples, expected) in [
            ([9007199254740995, 0, 0], Num::Float(3002399751580331.5)),
            ([-9007199254740995, 0, 0], Num::Float(-3002399751580331.5)),
            ([i64::MAX, i64::MIN, 1], Num::Int(0)),
        ] {
            assert_eq!(mean_samples(&samples).unwrap(), expected);
            assert_eq!(mean(&samples.map(Num::Int)).unwrap(), expected);
        }
    }

    #[test]
    fn integer_statistics_round_after_adding() {
        use Num::{Float, Int};
        assert_eq!(Int(i64::MAX).add(Int(1025)), Float(9223372036854775808.0));
        assert_eq!(Int(i64::MAX).sub(Int(-1025)), Float(9223372036854775808.0));
        assert_eq!(
            median(&[Int(i64::MAX), Int(i64::MIN)]).unwrap(),
            Float(-0.5)
        );
        assert_eq!(
            mean(&[Int(9007199254740995), Int(0), Int(0)]).unwrap(),
            Float(3002399751580331.5)
        );
        assert_eq!(
            mean(&[Int(i64::MAX), Int(i64::MIN), Float(1.0)]).unwrap(),
            Float(0.0)
        );
    }

    #[test]
    fn adjacent_large_integer_samples_still_have_dispersion() {
        for base in [i64::MIN, -(1_i64 << 53) - 1, 1_i64 << 53, i64::MAX - 1] {
            let got = stdev(&[Num::Int(base), Num::Int(base + 1)]).unwrap();
            assert_eq!(got, 0.5_f64.sqrt(), "{base}");
        }
    }

    #[test]
    fn python_statistics_types_and_values() {
        let ints = [Num::Int(1), Num::Int(3), Num::Int(20)];
        assert_eq!(
            stats(&ints).unwrap(),
            json!({"n": 3, "median": 3, "mean": 8, "min": 1, "max": 20, "stdev": stdev(&ints).unwrap()})
        );
        assert_eq!(
            median(&[Num::Int(1), Num::Int(3)]).unwrap(),
            Num::Float(2.0)
        );
        assert!(mean(&[]).is_err());
        assert!(mean_samples(&[]).is_err());
        for samples in [[i64::MIN, i64::MAX], [i64::MAX; 2], [i64::MIN; 2], [1, 3]] {
            assert_eq!(
                mean_samples(&samples).unwrap(),
                mean(&samples.map(Num::Int)).unwrap()
            );
        }
        assert_eq!(mean(&[Num::Int(1), Num::Int(2)]).unwrap(), Num::Float(1.5));
        for bound in [i64::MIN, i64::MAX] {
            assert_eq!(mean(&[Num::Int(bound); 3]).unwrap(), Num::Int(bound));
        }
        assert_eq!(
            mean(&[Num::Int(i64::MAX), Num::Int(i64::MIN)]).unwrap(),
            Num::Float(-0.5)
        );
        assert_eq!(
            mean(&[Num::Int(1), Num::Int(2), Num::Float(3.)]).unwrap(),
            Num::Float(2.)
        );
        assert_eq!(stats(&[Num::Float(0.5)]).unwrap()["stdev"], json!(0));
        assert!(
            (stdev(&[
                Num::Int(2),
                Num::Int(4),
                Num::Int(4),
                Num::Int(4),
                Num::Int(5),
                Num::Int(5),
                Num::Int(7),
                Num::Int(9)
            ])
            .unwrap()
                - 2.138089935299395)
                .abs()
                < 1e-12
        );
        assert!(stats(&[Num::Float(f64::INFINITY)]).is_err());
        // Python 3.14 `statistics`: exact sums, one rounding.
        let floats = |values: &[f64]| values.iter().map(|&v| Num::Float(v)).collect::<Vec<_>>();
        assert_eq!(
            stdev(&floats(&[0.1, 0.2, 0.3, 0.7])).unwrap(),
            0.26299556396765833
        );
        assert_eq!(
            mean(&floats(&[0.1, 0.2, 0.3, 0.7])).unwrap(),
            Num::Float(0.325)
        );
        assert_eq!(
            stdev(&floats(&[1e16, 1.0, -1e16, 3.5])).unwrap(),
            8164965809277260.0
        );
        assert_eq!(
            stdev(&floats(&[706.5, 719.5, 732.5, 745.5, 758.5, 771.5])).unwrap(),
            24.320773014030618
        );
        assert_eq!(mean(&floats(&[1.1, 2.2, 3.3])).unwrap(), Num::Float(2.2));
        assert_eq!(
            stdev(&floats(&[1.1, 2.2, 3.3, 4.4, 5.5])).unwrap(),
            1.7392527130926085
        );
        assert!(py_eq(
            &json!({"a": 1, "b": [2.0]}),
            &json!({"b": [2], "a": 1.0})
        ));
    }
}
