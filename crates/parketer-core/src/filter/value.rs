//! Parsing what the user typed: exact numbers, floats, booleans, dates and
//! times.

use arrow::datatypes::i256;
use chrono::{NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};

use crate::Lang;

/// What is wrong with a typed value; the message doubles as a hint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueError {
    Empty,
    Number,
    Integer,
    Boolean,
    Date,
    DateTime,
    Time,
    /// `>`, `<`, `≥`, `≤` with NaN.
    NanOrder,
    /// "=" / "≠" on a UUID column with text that is not a UUID.
    Uuid,
}

impl ValueError {
    pub fn message(self, lang: Lang) -> &'static str {
        match self {
            ValueError::Empty => lang.pick("Введите значение", "Enter a value"),
            ValueError::Number => lang.pick(
                "Введите число, например 42 или 3,14",
                "Enter a number, e.g. 42 or 3.14",
            ),
            ValueError::Integer => lang.pick(
                "Введите число, например 42 или -7",
                "Enter a number, e.g. 42 or -7",
            ),
            ValueError::Boolean => lang.pick("Введите true или false", "Enter true or false"),
            ValueError::Date => lang.pick("Введите дату: ГГГГ-ММ-ДД", "Enter a date: YYYY-MM-DD"),
            ValueError::DateTime => lang.pick(
                "Введите дату: ГГГГ-ММ-ДД или ГГГГ-ММ-ДД ЧЧ:ММ:СС",
                "Enter a date: YYYY-MM-DD or YYYY-MM-DD HH:MM:SS",
            ),
            ValueError::Time => lang.pick("Введите время: ЧЧ:ММ:СС", "Enter a time: HH:MM:SS"),
            ValueError::NanOrder => lang.pick(
                "NaN можно сравнивать только через = и ≠",
                "NaN can only be used with = and ≠",
            ),
            ValueError::Uuid => lang.pick(
                "Введите UUID, например 123e4567-e89b-12d3-a456-426614174000",
                "Enter a UUID, e.g. 123e4567-e89b-12d3-a456-426614174000",
            ),
        }
    }
}

/// Removes spaces people put between digit groups.
fn squeeze(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}' | '\u{2009}' | '_' | '\''))
        .collect()
}

/// An exact decimal number `mantissa / 10^scale`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Exact {
    pub mantissa: i256,
    pub scale: u32,
}

/// Parses `-12 345,678` exactly. At most 76 significant digits.
pub(crate) fn parse_exact(text: &str) -> Result<Exact, ValueError> {
    let s = squeeze(text);
    if s.is_empty() {
        return Err(ValueError::Empty);
    }
    let (negative, body) = match s.as_bytes()[0] {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, &s[..]),
    };
    let (int, frac) = match body.find(['.', ',']) {
        Some(i) => (&body[..i], &body[i + 1..]),
        None => (body, ""),
    };
    let digits_only = |p: &str| p.bytes().all(|b| b.is_ascii_digit());
    if (int.is_empty() && frac.is_empty()) || !digits_only(int) || !digits_only(frac) {
        return Err(ValueError::Number);
    }
    let frac = frac.trim_end_matches('0');
    let all: String = format!("{int}{frac}");
    let all = all.trim_start_matches('0');
    if all.len() > 76 {
        return Err(ValueError::Number);
    }
    let mut mantissa = i256::ZERO;
    let ten = i256::from_i128(10);
    for b in all.bytes() {
        mantissa = mantissa
            .checked_mul(ten)
            .and_then(|m| m.checked_add(i256::from_i128((b - b'0') as i128)))
            .ok_or(ValueError::Number)?;
    }
    if negative {
        mantissa = mantissa.wrapping_neg();
    }
    Ok(Exact {
        mantissa,
        scale: frac.len() as u32,
    })
}

/// The value at a column scale `s` as the half-open range of integers
/// `[lo, hi)` it stands for: an exact value `v` is `[v, v + 1)`, a value
/// between two representable ones is the empty range at the next one.
/// Values beyond `i256` saturate.
pub(crate) fn exact_range(value: Exact, scale: u32) -> (i256, i256) {
    let ten = i256::from_i128(10);
    let saturated = if value.mantissa < i256::ZERO {
        (i256::MIN, i256::MIN)
    } else {
        (i256::MAX, i256::MAX)
    };
    if value.scale <= scale {
        let Some(factor) = ten.checked_pow(scale - value.scale) else {
            return if value.mantissa == i256::ZERO {
                (i256::ZERO, i256::ONE)
            } else {
                saturated
            };
        };
        let Some(v) = value.mantissa.checked_mul(factor) else {
            return saturated;
        };
        (v, v.checked_add(i256::ONE).unwrap_or(i256::MAX))
    } else {
        // More digits than the column keeps: floor, and note exactness.
        let Some(divisor) = ten.checked_pow(value.scale - scale) else {
            // |value| < 1 at this scale.
            return if value.mantissa < i256::ZERO {
                (i256::ZERO, i256::ZERO)
            } else {
                (i256::ONE, i256::ONE)
            };
        };
        let (q, r) = (value.mantissa / divisor, value.mantissa % divisor);
        let floor = if r < i256::ZERO { q - i256::ONE } else { q };
        let next = floor.checked_add(i256::ONE).unwrap_or(i256::MAX);
        if r == i256::ZERO {
            (floor, next)
        } else {
            (next, next)
        }
    }
}

/// Parses a floating-point number; `,` works as the decimal point.
pub(crate) fn parse_float(text: &str) -> Result<f64, ValueError> {
    let s = squeeze(text).replace(',', ".");
    if s.is_empty() {
        return Err(ValueError::Empty);
    }
    let lower = s.to_ascii_lowercase();
    match lower.trim_start_matches(['+', '-']) {
        "nan" => return Ok(f64::NAN),
        "inf" | "infinity" | "∞" => {
            return Ok(if lower.starts_with('-') {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            });
        }
        _ => {}
    }
    // Rust also accepts "inf"/"nan" spellings handled above; keep digits only.
    if !lower
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e'))
    {
        return Err(ValueError::Number);
    }
    lower.parse::<f64>().map_err(|_| ValueError::Number)
}

pub(crate) fn parse_bool(text: &str) -> Result<bool, ValueError> {
    let s = text.trim().to_lowercase();
    match s.as_str() {
        "" => Err(ValueError::Empty),
        "да" | "д" | "true" | "t" | "yes" | "y" | "1" | "истина" => Ok(true),
        "нет" | "н" | "false" | "f" | "no" | "n" | "0" | "ложь" => Ok(false),
        _ => Err(ValueError::Boolean),
    }
}

/// A typed moment and the length of the period it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Moment {
    pub start: NaiveDateTime,
    /// `None` for a whole day (its length depends on the time zone).
    pub step: Option<TimeDelta>,
}

impl Moment {
    pub fn end(&self) -> NaiveDateTime {
        match self.step {
            Some(step) => self.start + step,
            None => self.start + TimeDelta::days(1),
        }
    }
}

/// `HH:MM`, `HH:MM:SS` or `HH:MM:SS.fff`; with the period it names.
pub(crate) fn parse_time(text: &str) -> Option<(NaiveTime, TimeDelta)> {
    let s = text.trim();
    let parts: Vec<&str> = s.split(':').collect();
    let num = |p: &str| -> Option<u32> {
        (!p.is_empty() && p.len() <= 2 && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse().ok())
            .flatten()
    };
    match parts.as_slice() {
        [h, m] => Some((
            NaiveTime::from_hms_opt(num(h)?, num(m)?, 0)?,
            TimeDelta::minutes(1),
        )),
        [h, m, sec] => {
            let (whole, frac) = match sec.split_once(['.', ',']) {
                Some((w, f)) => (w, f),
                None => (*sec, ""),
            };
            if frac.len() > 9 || !frac.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let nanos = if frac.is_empty() {
                0
            } else {
                frac.parse::<u32>().ok()? * 10u32.pow(9 - frac.len() as u32)
            };
            let step = TimeDelta::nanoseconds(10i64.pow(9 - frac.len() as u32));
            Some((
                NaiveTime::from_hms_nano_opt(num(h)?, num(m)?, num(whole)?, nanos)?,
                step,
            ))
        }
        _ => None,
    }
}

fn parse_date(text: &str) -> Option<NaiveDate> {
    let s = text.trim();
    // Exactly YYYY-MM-DD (chrono would also take "2024-1-5").
    let ok = s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-';
    ok.then(|| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .flatten()
}

/// `YYYY-MM-DD` or `YYYY-MM-DD HH:MM[:SS[.fff]]` (a `T` works as well).
pub(crate) fn parse_moment(text: &str) -> Result<Moment, ValueError> {
    let s = text.trim();
    if s.is_empty() {
        return Err(ValueError::Empty);
    }
    if let Some(date) = parse_date(s) {
        return Ok(Moment {
            start: date.and_time(NaiveTime::MIN),
            step: None,
        });
    }
    let (d, t) = s.split_once([' ', 'T']).ok_or(ValueError::DateTime)?;
    let date = parse_date(d).ok_or(ValueError::DateTime)?;
    let (time, step) = parse_time(t.trim()).ok_or(ValueError::DateTime)?;
    Ok(Moment {
        start: date.and_time(time),
        step: Some(step),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(s: &str) -> (i128, u32) {
        let e = parse_exact(s).unwrap();
        (e.mantissa.to_i128().unwrap(), e.scale)
    }

    fn range(s: &str, scale: u32) -> (i128, i128) {
        let (lo, hi) = exact_range(parse_exact(s).unwrap(), scale);
        (lo.to_i128().unwrap(), hi.to_i128().unwrap())
    }

    #[test]
    fn exact_numbers() {
        assert_eq!(ex("42"), (42, 0));
        assert_eq!(ex("-7"), (-7, 0));
        assert_eq!(ex("+3,14"), (314, 2));
        assert_eq!(ex("1 234 567.50"), (12345675, 1));
        assert_eq!(ex("0.000"), (0, 0));
        assert_eq!(ex(".5"), (5, 1));
        assert_eq!(ex("5."), (5, 0));
        for bad in ["", "abc", "1.2.3", "1e5", "--1", "1,2,3", "."] {
            assert!(parse_exact(bad).is_err(), "{bad}");
        }
        assert!(parse_exact(&"9".repeat(77)).is_err());
        assert!(parse_exact(&"9".repeat(76)).is_ok());
    }

    #[test]
    fn exact_ranges() {
        // Integers (scale 0).
        assert_eq!(range("5", 0), (5, 6));
        assert_eq!(range("2.5", 0), (3, 3));
        assert_eq!(range("-2.5", 0), (-2, -2));
        assert_eq!(range("-3", 0), (-3, -2));
        // decimal(12,2).
        assert_eq!(range("1.5", 2), (150, 151));
        assert_eq!(range("1.005", 2), (101, 101));
        assert_eq!(range("-1.005", 2), (-100, -100));
        assert_eq!(range("1.010", 2), (101, 102));
        // Tiny fractions at a coarse scale.
        let tiny = format!("0.{}1", "0".repeat(70));
        assert_eq!(range(&tiny, 0), (1, 1));
        assert_eq!(range(&format!("-{tiny}"), 0), (0, 0));
        // Huge values saturate.
        let (lo, _) = exact_range(parse_exact(&"9".repeat(76)).unwrap(), 10);
        assert_eq!(lo, i256::MAX);
    }

    #[test]
    fn floats() {
        assert_eq!(parse_float("3,5").unwrap(), 3.5);
        assert_eq!(parse_float("-1e3").unwrap(), -1000.0);
        assert_eq!(parse_float("1 000.25").unwrap(), 1000.25);
        assert!(parse_float("NaN").unwrap().is_nan());
        assert_eq!(parse_float("-inf").unwrap(), f64::NEG_INFINITY);
        assert!(parse_float("abc").is_err());
        assert!(parse_float("1.2.3").is_err());
        assert_eq!(parse_float(" "), Err(ValueError::Empty));
    }

    #[test]
    fn booleans() {
        assert_eq!(parse_bool("Да"), Ok(true));
        assert_eq!(parse_bool("нет"), Ok(false));
        assert_eq!(parse_bool("TRUE"), Ok(true));
        assert_eq!(parse_bool("0"), Ok(false));
        assert_eq!(parse_bool("может"), Err(ValueError::Boolean));
    }

    #[test]
    fn moments() {
        let m = parse_moment("2024-03-01").unwrap();
        assert_eq!(m.start.to_string(), "2024-03-01 00:00:00");
        assert_eq!(m.end().to_string(), "2024-03-02 00:00:00");
        let m = parse_moment("2024-03-01 10:15").unwrap();
        assert_eq!(m.end().to_string(), "2024-03-01 10:16:00");
        let m = parse_moment("2024-03-01T10:15:30").unwrap();
        assert_eq!(m.end().to_string(), "2024-03-01 10:15:31");
        let m = parse_moment("2024-03-01 10:15:30.25").unwrap();
        assert_eq!(m.start.to_string(), "2024-03-01 10:15:30.250");
        assert_eq!(m.end().to_string(), "2024-03-01 10:15:30.260");
        for bad in [
            "2024-3-1",
            "2024-02-30",
            "01.03.2024",
            "2024-03-01 25:00",
            "x",
        ] {
            assert!(parse_moment(bad).is_err(), "{bad}");
        }
        let (t, step) = parse_time("23:59:59.999").unwrap();
        assert_eq!(t.to_string(), "23:59:59.999");
        assert_eq!(step, TimeDelta::milliseconds(1));
        assert!(parse_time("24:00").is_none());
    }
}
