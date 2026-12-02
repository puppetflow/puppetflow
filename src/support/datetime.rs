use laravel::time::{SignedDuration, Timestamp, civil, fmt, tz};

use crate::config::app::AppSettings;

/// Reads a date like `Carbon::parse` does for the formats clients send: ISO 8601 with or without
/// fraction and offset, `Y-m-d H:i:s`, a bare date, RFC 2822 and `@<unix seconds>`. Dates without
/// an offset are in the application timezone.
pub fn parse(text: &str) -> Option<Timestamp> {
    let text = text.trim();
    if let Some(seconds) = text.strip_prefix('@') {
        let seconds: f64 = seconds.parse().ok()?;
        return Timestamp::from_duration(SignedDuration::try_from_secs_f64(seconds).ok()?).ok();
    }
    if let Ok(timestamp) = text.parse::<Timestamp>() {
        return Some(timestamp);
    }
    if let Ok(datetime) = text.parse::<civil::DateTime>() {
        return app_timezone().to_timestamp(datetime).ok();
    }

    fmt::rfc2822::parse(text).ok().map(|zoned| zoned.timestamp())
}

pub fn app_timezone() -> tz::TimeZone {
    tz::TimeZone::get(&laravel::config().section::<AppSettings>().timezone).unwrap_or(tz::TimeZone::UTC)
}
