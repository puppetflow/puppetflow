use std::io;

use laravel::time::Timestamp;
use serde::{Serialize, Serializer};
use serde_json::ser::Formatter;
use serde_json::{Map, Value};

const FORMAT: &str = "%Y-%m-%dT%H:%M:%S%.6fZ";

/// Serializes like the frontend has always received dates: `2026-10-05T19:30:00.000000Z`.
pub fn php_datetime<S: Serializer>(value: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&format(value))
}

pub fn php_datetime_option<S: Serializer>(value: &Option<Timestamp>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => php_datetime(value, serializer),
        None => serializer.serialize_none(),
    }
}

pub fn format(value: &Timestamp) -> String {
    value.strftime(FORMAT).to_string()
}

/// Inserts `key` right after `after`, where the column sits in the table, or last without `after`.
pub fn insert_after(map: &mut Map<String, Value>, after: &str, key: &str, value: Value) {
    let index = map
        .keys()
        .position(|existing| existing == after)
        .map_or(map.len(), |index| index + 1);
    map.shift_insert(index, key.to_owned(), value);
}

/// Moves `keys` to the front of the object, in that order.
pub fn with_leading_keys(value: Value, keys: &[&str]) -> Value {
    let Value::Object(mut object) = value else {
        return value;
    };
    let mut ordered = serde_json::Map::with_capacity(object.len());
    for key in keys {
        if let Some(item) = object.shift_remove(*key) {
            ordered.insert((*key).to_owned(), item);
        }
    }
    ordered.extend(object);

    Value::Object(ordered)
}

/// A float the way `json_encode` writes it, which drops a zero fraction below 1e15.
pub fn php_float(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return Value::from(value as i64);
    }

    serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
}

/// The text `json_encode` writes without flags: compact, with escaped slashes, non-ASCII
/// characters as `\u` escapes, and floats in their shortest form without a zero fraction.
pub fn php_encode(value: &(impl Serialize + ?Sized)) -> String {
    let mut output = Vec::with_capacity(128);
    let mut serializer = serde_json::Serializer::with_formatter(&mut output, PhpFormatter);
    value
        .serialize(&mut serializer)
        .expect("a JSON value always serializes");

    String::from_utf8(output).expect("the encoded JSON is ASCII")
}

struct PhpFormatter;

impl Formatter for PhpFormatter {
    fn write_f32<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: f32) -> io::Result<()> {
        self.write_f64(writer, f64::from(value))
    }

    fn write_f64<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        writer.write_all(php_float_text(value).as_bytes())
    }

    /// A number kept as its source text, which `json_decode` reads as an int when it has no
    /// fraction or exponent and fits 64 bits, and as a float otherwise.
    fn write_number_str<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: &str) -> io::Result<()> {
        if !value.contains(['.', 'e', 'E'])
            && let Ok(integer) = value.parse::<i64>()
        {
            return write!(writer, "{integer}");
        }

        writer.write_all(php_float_text(value.parse::<f64>().unwrap_or(0.0)).as_bytes())
    }

    fn write_string_fragment<W: ?Sized + io::Write>(&mut self, writer: &mut W, fragment: &str) -> io::Result<()> {
        let mut plain = 0;
        for (index, character) in fragment.char_indices() {
            if character.is_ascii() && character != '/' {
                continue;
            }
            writer.write_all(&fragment.as_bytes()[plain..index])?;
            plain = index + character.len_utf8();
            if character == '/' {
                writer.write_all(b"\\/")?;
                continue;
            }
            let mut units = [0u16; 2];
            for unit in character.encode_utf16(&mut units) {
                write!(writer, "\\u{unit:04x}")?;
            }
        }

        writer.write_all(&fragment.as_bytes()[plain..])
    }
}

/// Shortest round-trip digits, written in exponent form when the decimal point falls more than
/// 17 digits left or 4 digits right of them, as `1.0e+25` or `1.0e-5`.
fn php_float_text(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_owned();
    }

    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let digits = mantissa.replace('.', "");
    let point = exponent.parse::<i32>().unwrap_or(0) + 1;
    let sign = if value.is_sign_negative() { "-" } else { "" };

    if !(-3..=17).contains(&point) {
        let fraction = if digits.len() > 1 { &digits[1..] } else { "0" };
        let exponent = point - 1;
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        return format!("{sign}{}.{fraction}e{exponent_sign}{}", &digits[..1], exponent.abs());
    }

    if point <= 0 {
        return format!("{sign}0.{}{digits}", "0".repeat(point.unsigned_abs() as usize));
    }

    let point = point as usize;
    if digits.len() <= point {
        return format!("{sign}{digits}{}", "0".repeat(point - digits.len()));
    }

    format!("{sign}{}.{}", &digits[..point], &digits[point..])
}
