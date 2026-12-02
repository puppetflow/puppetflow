use laravel::time::Timestamp;
use laravel::time::civil::{Date, DateTime};
use laravel::time::tz::TimeZone;

/// Reads the date-times users and databases write: RFC 3339 with or without an offset, with a
/// space or a `T`, or a bare date. Times without an offset are UTC.
pub fn parse(text: &str) -> Option<Timestamp> {
    let text = text.trim();
    if let Ok(timestamp) = text.parse::<Timestamp>() {
        return Some(timestamp);
    }
    if let Some(timestamp) = short_offset(text) {
        return Some(timestamp);
    }
    if let Ok(datetime) = text.parse::<DateTime>() {
        return datetime
            .to_zoned_datetime(TimeZone::UTC)
            .ok()
            .map(|zoned| zoned.timestamp());
    }

    text.parse::<Date>()
        .ok()
        .and_then(|date| date.to_zoned_datetime(TimeZone::UTC).ok())
        .map(|zoned| zoned.timestamp())
}

/// ISO 8601 in UTC, such as `2026-10-05T19:30:00+00:00`.
pub fn iso8601(timestamp: Timestamp) -> String {
    timestamp.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}

/// A `timestamptz` the way PostgreSQL prints it in UTC, such as `2026-10-05 19:30:00+00`.
pub fn postgres_text(timestamp: Timestamp) -> String {
    let mut text = timestamp.strftime("%Y-%m-%d %H:%M:%S").to_string();
    let micros = timestamp.subsec_microsecond();
    if micros > 0 {
        let fraction = format!("{micros:06}");
        text.push('.');
        text.push_str(fraction.trim_end_matches('0'));
    }
    text.push_str("+00");

    text
}

/// `2026-10-05 19:30:00+00`, the short offset PostgreSQL prints.
fn short_offset(text: &str) -> Option<Timestamp> {
    let split = text.len().checked_sub(3)?;
    let (head, offset) = (text.get(..split)?, text.get(split..)?);
    let is_offset = offset.starts_with(['+', '-']) && offset[1..].bytes().all(|byte| byte.is_ascii_digit());
    if !is_offset {
        return None;
    }

    format!("{}{offset}:00", head.replacen(' ', "T", 1)).parse().ok()
}
