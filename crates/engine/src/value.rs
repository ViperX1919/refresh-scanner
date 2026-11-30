//! Value types: parsing user input, formatting memory and comparing.

use crate::Result;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ValueType {
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
    /// UTF-8 / ASCII text.
    Text,
    /// UTF-16 text (Unity and most Windows games).
    Utf16,
    /// Byte pattern such as `48 8B ?? 05`.
    Bytes,
}

impl ValueType {
    /// Size in bytes, or `None` for variable-length types.
    pub fn fixed_size(self) -> Option<usize> {
        match self {
            Self::I8 => Some(1),
            Self::I16 => Some(2),
            Self::I32 | Self::F32 => Some(4),
            Self::I64 | Self::F64 => Some(8),
            Self::Text | Self::Utf16 | Self::Bytes => None,
        }
    }

    pub fn alignment(self) -> usize {
        match self {
            Self::I8 | Self::Text | Self::Bytes => 1,
            Self::I16 | Self::Utf16 => 2,
            _ => 4,
        }
    }

    pub fn is_numeric(self) -> bool {
        self.fixed_size().is_some()
    }

    pub fn is_integer(self) -> bool {
        matches!(self, Self::I8 | Self::I16 | Self::I32 | Self::I64)
    }

    /// A number moved by `step`, which must be whole for integer types. Integers
    /// stop at their limits instead of wrapping round.
    pub fn nudge(self, a: &[u8], step: f64) -> Vec<u8> {
        let whole = step as i64;
        match self {
            // Single bytes are shown unsigned, so they stop at 0 and 255.
            Self::I8 => vec![(a[0] as i64).saturating_add(whole).clamp(0, 255) as u8],
            Self::I16 => i16::from_le_bytes(arr(a))
                .saturating_add(whole.clamp(i16::MIN.into(), i16::MAX.into()) as i16)
                .to_le_bytes()
                .to_vec(),
            Self::I32 => i32::from_le_bytes(arr(a))
                .saturating_add(whole.clamp(i32::MIN.into(), i32::MAX.into()) as i32)
                .to_le_bytes()
                .to_vec(),
            Self::I64 => i64::from_le_bytes(arr(a))
                .saturating_add(whole)
                .to_le_bytes()
                .to_vec(),
            Self::F32 => (f32::from_le_bytes(arr(a)) + step as f32)
                .to_le_bytes()
                .to_vec(),
            Self::F64 => (f64::from_le_bytes(arr(a)) + step).to_le_bytes().to_vec(),
            Self::Text | Self::Utf16 | Self::Bytes => a.to_vec(),
        }
    }

    /// Formats raw memory. `bytes` should be as long as the value.
    pub fn format(self, bytes: &[u8]) -> String {
        if let Some(size) = self.fixed_size() {
            if bytes.len() < size {
                return "??".into();
            }
        }
        match self {
            // Single bytes are usually flags or counters, so show them unsigned.
            Self::I8 => bytes[0].to_string(),
            Self::I16 => i16::from_le_bytes(arr(bytes)).to_string(),
            Self::I32 => i32::from_le_bytes(arr(bytes)).to_string(),
            Self::I64 => i64::from_le_bytes(arr(bytes)).to_string(),
            Self::F32 => format_float(f32::from_le_bytes(arr(bytes)) as f64, 7),
            Self::F64 => format_float(f64::from_le_bytes(arr(bytes)), 12),
            Self::Text => String::from_utf8_lossy(bytes).replace('\0', "·"),
            Self::Utf16 => {
                let units: Vec<u16> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                String::from_utf16_lossy(&units).replace('\0', "·")
            }
            Self::Bytes => bytes
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" "),
        }
    }

    /// Turns typed text into the exact bytes to write.
    pub fn encode(self, text: &str) -> Result<Vec<u8>> {
        let t = text.trim();
        let bad = || format!("'{t}' is not a valid value for this type");
        Ok(match self {
            Self::I8 => vec![parse_int(t, i8::MIN as i128, u8::MAX as i128).ok_or_else(bad)? as u8],
            Self::I16 => (parse_int(t, i16::MIN as i128, u16::MAX as i128).ok_or_else(bad)? as u16)
                .to_le_bytes()
                .to_vec(),
            Self::I32 => (parse_int(t, i32::MIN as i128, u32::MAX as i128).ok_or_else(bad)? as u32)
                .to_le_bytes()
                .to_vec(),
            Self::I64 => (parse_int(t, i64::MIN as i128, u64::MAX as i128).ok_or_else(bad)? as u64)
                .to_le_bytes()
                .to_vec(),
            Self::F32 => (parse_float(t).ok_or_else(bad)? as f32)
                .to_le_bytes()
                .to_vec(),
            Self::F64 => parse_float(t).ok_or_else(bad)?.to_le_bytes().to_vec(),
            Self::Text if !text.is_empty() => text.as_bytes().to_vec(),
            Self::Utf16 if !text.is_empty() => {
                text.encode_utf16().flat_map(u16::to_le_bytes).collect()
            }
            Self::Bytes => {
                let p = Pattern::parse(t)?;
                if p.mask.iter().any(|&m| !m) {
                    return Err("Wildcards cannot be written".into());
                }
                p.bytes
            }
            _ => return Err("Enter some text".into()),
        })
    }

    /// Numeric ordering of two values of this type. `None` for NaN or text.
    pub fn order(self, a: &[u8], b: &[u8]) -> Option<Ordering> {
        Some(match self {
            Self::I8 => a[0].cmp(&b[0]),
            Self::I16 => i16::from_le_bytes(arr(a)).cmp(&i16::from_le_bytes(arr(b))),
            Self::I32 => i32::from_le_bytes(arr(a)).cmp(&i32::from_le_bytes(arr(b))),
            Self::I64 => i64::from_le_bytes(arr(a)).cmp(&i64::from_le_bytes(arr(b))),
            Self::F32 => f32::from_le_bytes(arr(a)).partial_cmp(&f32::from_le_bytes(arr(b)))?,
            Self::F64 => f64::from_le_bytes(arr(a)).partial_cmp(&f64::from_le_bytes(arr(b)))?,
            _ => return None,
        })
    }

    /// Any numeric value as a float, for sorting and cleaning. NaN for text.
    pub fn number(self, a: &[u8]) -> f64 {
        match self {
            Self::I8 => a[0] as f64,
            Self::I16 => i16::from_le_bytes(arr(a)) as f64,
            Self::I32 => i32::from_le_bytes(arr(a)) as f64,
            Self::I64 => i64::from_le_bytes(arr(a)) as f64,
            _ => self.as_f64(a),
        }
    }

    /// Value as a float, used for range matching on float types.
    pub fn as_f64(self, a: &[u8]) -> f64 {
        match self {
            Self::F32 => f32::from_le_bytes(arr(a)) as f64,
            Self::F64 => f64::from_le_bytes(arr(a)),
            _ => f64::NAN,
        }
    }
}

fn arr<const N: usize>(b: &[u8]) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(&b[..N]);
    out
}

fn format_float(v: f64, digits: usize) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    if v != 0.0 && (v.abs() >= 1e15 || v.abs() < 1e-5) {
        return format!("{v:.4e}");
    }
    let int_digits = if v.abs() < 1.0 {
        1
    } else {
        v.abs().log10() as usize + 1
    };
    let s = format!("{:.*}", digits.saturating_sub(int_digits), v);
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn parse_int(t: &str, min: i128, max: i128) -> Option<i128> {
    let v = match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(hex) => i128::from_str_radix(hex, 16).ok()?,
        None => t.parse::<i128>().ok()?,
    };
    (min..=max).contains(&v).then_some(v)
}

/// Accepts both `1.5` and `1,5`.
pub fn parse_float(t: &str) -> Option<f64> {
    let v: f64 = t.trim().replace(',', ".").parse().ok()?;
    v.is_finite().then_some(v)
}

/// How far a float may be from the typed text and still count as "exact":
/// half of the last typed decimal place.
pub fn float_tolerance(text: &str) -> f64 {
    let t = text.trim().replace(',', ".");
    if t.contains(['e', 'E']) {
        return parse_float(&t).map_or(0.0, |v| v.abs() * 1e-6);
    }
    let decimals = t.split_once('.').map_or(0, |(_, d)| d.len());
    0.5 * 10f64.powi(-(decimals.min(30) as i32))
}

/// A byte string with optional wildcards.
#[derive(Clone, Debug)]
pub struct Pattern {
    pub bytes: Vec<u8>,
    /// `false` marks a wildcard position.
    pub mask: Vec<bool>,
}

impl Pattern {
    pub fn exact(bytes: Vec<u8>) -> Self {
        let mask = vec![true; bytes.len()];
        Self { bytes, mask }
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut bytes = Vec::new();
        let mut mask = Vec::new();
        for token in text.split_whitespace() {
            if token == "?" || token == "??" {
                bytes.push(0);
                mask.push(false);
            } else {
                let b = u8::from_str_radix(token, 16)
                    .ok()
                    .filter(|_| token.len() <= 2)
                    .ok_or_else(|| format!("'{token}' is not a hex byte"))?;
                bytes.push(b);
                mask.push(true);
            }
        }
        if !mask.iter().any(|&m| m) {
            return Err("Enter bytes such as: 48 8B ?? 05".into());
        }
        Ok(Self { bytes, mask })
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn matches(&self, data: &[u8]) -> bool {
        data.len() >= self.len()
            && self
                .bytes
                .iter()
                .zip(&self.mask)
                .zip(data)
                .all(|((b, &m), d)| !m || b == d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_and_encode_round_trip() {
        for (ty, text) in [
            (ValueType::I8, "200"),
            (ValueType::I16, "-5"),
            (ValueType::I32, "100000"),
            (ValueType::I64, "-9000000000"),
            (ValueType::F32, "12.5"),
            (ValueType::F64, "-0.125"),
        ] {
            assert_eq!(ty.format(&ty.encode(text).unwrap()), text);
        }
    }

    #[test]
    fn nudging_stops_at_the_limits() {
        let n =
            |ty: ValueType, from: &str, step| ty.format(&ty.nudge(&ty.encode(from).unwrap(), step));
        assert_eq!(n(ValueType::I8, "250", 10.0), "255");
        assert_eq!(n(ValueType::I8, "3", -10.0), "0");
        assert_eq!(n(ValueType::I16, "32000", 10000.0), "32767");
        assert_eq!(n(ValueType::I32, "5", -8.0), "-3");
        assert_eq!(n(ValueType::F32, "1.5", -0.25), "1.25");
    }

    #[test]
    fn rejects_out_of_range() {
        assert!(ValueType::I8.encode("300").is_err());
        assert!(ValueType::I32.encode("abc").is_err());
    }

    #[test]
    fn tolerance_follows_typed_decimals() {
        assert_eq!(float_tolerance("12"), 0.5);
        assert!((float_tolerance("12.50") - 0.005).abs() < 1e-12);
    }

    #[test]
    fn patterns_with_wildcards() {
        let p = Pattern::parse("48 ?? 05").unwrap();
        assert!(p.matches(&[0x48, 0xff, 0x05]));
        assert!(!p.matches(&[0x48, 0xff, 0x06]));
        assert!(Pattern::parse("?? ??").is_err());
    }
}
