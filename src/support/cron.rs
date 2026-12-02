use std::cmp::Ordering;

use laravel::time::{Span, Timestamp, civil, tz};
use serde_json::Value;

use crate::support::coerce;

const ALIASES: [(&str, &str); 7] = [
    ("@yearly", "0 0 1 1 *"),
    ("@annually", "0 0 1 1 *"),
    ("@monthly", "0 0 1 * *"),
    ("@weekly", "0 0 * * 0"),
    ("@daily", "0 0 * * *"),
    ("@midnight", "0 0 * * *"),
    ("@hourly", "0 * * * *"),
];

const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];
const WEEKDAYS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];

const MINUTE: usize = 0;
const HOUR: usize = 1;
const DAY: usize = 2;
const MONTH: usize = 3;
const WEEKDAY: usize = 4;

/// The order in which fields are checked against a date.
const ORDER: [usize; 5] = [MONTH, DAY, WEEKDAY, HOUR, MINUTE];

const PHP_WHITESPACE: [char; 6] = [' ', '\t', '\n', '\r', '\x0B', '\x0C'];

/// Why a field couldn't be checked against a date.
enum Failure {
    /// A `RuntimeException`: only the half of a day-of-month/day-of-week pair that raised it is skipped.
    Runtime,
    /// Any other exception: the expression is not due.
    Logic,
    /// A PHP `Error`, which escapes `isDue` with this message.
    Fatal(String),
}

type Check = Result<bool, Failure>;

/// The local date and time, truncated to the minute, that an expression is checked against.
struct Moment<'a> {
    timezone: &'a tz::TimeZone,
    timestamp: Timestamp,
    date: civil::Date,
    hour: i64,
    minute: i64,
}

impl<'a> Moment<'a> {
    fn new(now: Timestamp, timezone: &'a tz::TimeZone) -> Self {
        let timestamp = Timestamp::from_second(now.as_second().div_euclid(60) * 60).unwrap_or(now);
        let local = timestamp.to_zoned_datetime(timezone.clone());

        Self {
            timezone,
            timestamp,
            date: local.date(),
            hour: i64::from(local.hour()),
            minute: i64::from(local.minute()),
        }
    }

    fn day(&self) -> i64 {
        i64::from(self.date.day())
    }

    fn days_in_month(&self) -> i64 {
        i64::from(self.date.days_in_month())
    }

    fn offset_at(&self, seconds: i64) -> i32 {
        Timestamp::from_second(self.timestamp.as_second() + seconds)
            .map_or(0, |timestamp| self.timezone.to_offset(timestamp).seconds())
    }

    /// Whether the time zone changed offset during the hour leading up to this moment.
    fn after_transition(&self) -> bool {
        let Ok(next_second) = Timestamp::from_second(self.timestamp.as_second() + 1) else {
            return false;
        };

        self.timezone
            .preceding(next_second)
            .next()
            .is_some_and(|transition| transition.timestamp().as_second() > self.timestamp.as_second() - 3600)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Minute,
    Hour,
    DayOfMonth,
    Month,
    DayOfWeek,
}

impl Field {
    fn at(position: usize) -> Option<Self> {
        match position {
            MINUTE => Some(Self::Minute),
            HOUR => Some(Self::Hour),
            DAY => Some(Self::DayOfMonth),
            MONTH => Some(Self::Month),
            WEEKDAY => Some(Self::DayOfWeek),
            _ => None,
        }
    }

    fn range(self) -> (i64, i64) {
        match self {
            Self::Minute => (0, 59),
            Self::Hour => (0, 23),
            Self::DayOfMonth => (1, 31),
            Self::Month => (1, 12),
            Self::DayOfWeek => (0, 7),
        }
    }

    fn literals(self) -> &'static [&'static str] {
        match self {
            Self::Month => &MONTHS,
            Self::DayOfWeek => &WEEKDAYS,
            _ => &[],
        }
    }

    /// Literal names such as `JAN` or `MON` become their number, counted from 1.
    fn convert_literals(self, value: &str) -> String {
        let upper = value.to_ascii_uppercase();
        self.literals()
            .iter()
            .position(|literal| *literal == upper)
            .map_or_else(|| value.to_owned(), |index| (index + 1).to_string())
    }

    fn validate(self, value: &str) -> bool {
        match self {
            Self::DayOfMonth => self.validate_day_of_month(value),
            Self::DayOfWeek => self.validate_day_of_week(value),
            _ => self.validate_basic(value),
        }
    }

    fn validate_basic(self, value: &str) -> bool {
        let value = self.convert_literals(value);
        if value == "*" {
            return true;
        }
        if value.contains(',') {
            return value.split(',').all(|item| self.validate(item));
        }
        if value.contains('/') {
            let mut parts = value.split('/');
            let range = parts.next().unwrap_or_default();
            let step = parts.next().unwrap_or_default();
            if is_numeric(range) {
                return false;
            }

            return self.validate(range) && filter_int(step).is_some_and(|step| step != 0);
        }
        if value.contains('-') {
            if value.matches('-').count() > 1 {
                return false;
            }
            let (first, second) = value.split_once('-').unwrap_or_default();
            let (first, second) = (self.convert_literals(first), self.convert_literals(second));
            if first == "*" || second == "*" {
                return false;
            }

            return self.validate(&first) && self.validate(&second);
        }
        if !is_numeric(&value) || value.contains('.') {
            return false;
        }

        let (start, end) = self.range();
        to_int(&value).is_some_and(|number| (start..=end).contains(&number))
    }

    fn validate_day_of_month(self, value: &str) -> bool {
        let basic = self.validate_basic(value);
        if value.contains(',') && (value.contains('W') || value.contains('L')) {
            return false;
        }
        if basic {
            return true;
        }

        if value == "?" || value == "L" {
            return true;
        }

        value.strip_suffix('W').is_some_and(|day| self.validate(day))
    }

    fn validate_day_of_week(self, value: &str) -> bool {
        if self.validate_basic(value) {
            return true;
        }
        if value == "?" {
            return true;
        }
        if value.contains('#') {
            let mut chunks = value.split('#');
            let weekday = self.convert_literals(chunks.next().unwrap_or_default());
            let nth = chunks.next().unwrap_or_default();
            if self.validate_basic(&weekday) && is_numeric(nth) && to_int(nth).is_some_and(|nth| (1..=5).contains(&nth))
            {
                return true;
            }
        }

        value.strip_suffix('L').is_some_and(|weekday| self.validate(weekday))
    }

    fn is_satisfied_by(self, moment: &Moment, value: &str) -> Check {
        if value == "?" && self != Self::Hour {
            return Ok(true);
        }

        match self {
            Self::Minute => self.is_satisfied(moment.minute, value),
            Self::Hour => self.hour_is_satisfied_by(moment, value),
            Self::DayOfMonth => self.day_of_month_is_satisfied_by(moment, value),
            Self::Month => self.is_satisfied(i64::from(moment.date.month()), &self.convert_literals(value)),
            Self::DayOfWeek => self.day_of_week_is_satisfied_by(moment, value),
        }
    }

    /// Around a daylight saving change the hour is also compared as if the clock had not moved.
    fn hour_is_satisfied_by(self, moment: &Moment, value: &str) -> Check {
        if self.is_satisfied(moment.hour, value)? {
            return Ok(true);
        }
        if !moment.after_transition() {
            return Ok(false);
        }

        let change = moment.offset_at(3600) - moment.offset_at(-3600);
        if change >= 3600 {
            return self.is_satisfied(moment.hour - 1, value);
        }
        if change <= -3600 {
            return self.is_satisfied(moment.hour + 1, value);
        }

        Ok(false)
    }

    fn day_of_month_is_satisfied_by(self, moment: &Moment, value: &str) -> Check {
        if value == "L" {
            return Ok(moment.day() == moment.days_in_month());
        }
        if let Some(position) = value.find('W').filter(|position| *position > 0) {
            let target = php_int(&value[..position]);

            return nearest_weekday(moment.date.year(), moment.date.month(), target)
                .map(|nearest| moment.day() == i64::from(nearest.day()))
                .ok_or(Failure::Runtime);
        }

        self.is_satisfied(moment.day(), value)
    }

    fn day_of_week_is_satisfied_by(self, moment: &Moment, value: &str) -> Check {
        let mut value = self.convert_literals(value);
        let weekday = moment.date.weekday();

        if let Some(position) = value.find('L').filter(|position| *position > 0) {
            let target = php_int(&self.convert_literals(&value[..position])) % 7;

            return Ok(
                target == i64::from(weekday.to_sunday_zero_offset()) && moment.days_in_month() - moment.day() < 7
            );
        }

        if value.find('#').is_some_and(|position| position > 0) {
            let mut chunks = value.split('#');
            let target = chunks.next().unwrap_or_default();
            let nth = chunks.next().unwrap_or_default();
            if !is_numeric(nth) {
                return Err(Failure::Logic);
            }
            let nth = php_int(nth);
            let target = if target == "0" {
                7
            } else {
                php_int(&self.convert_literals(target))
            };
            if !(0..=7).contains(&target) || !(1..=5).contains(&nth) {
                return Err(Failure::Logic);
            }
            if i64::from(weekday.to_monday_one_offset()) != target {
                return Ok(false);
            }

            let mut count = 0;
            let mut day = 1;
            while day < moment.days_in_month() + 1 {
                let date = overflowing_date(moment.date.year(), i64::from(moment.date.month()), day);
                if date.is_some_and(|date| i64::from(date.weekday().to_monday_one_offset()) == target) {
                    count += 1;
                    if count >= nth {
                        break;
                    }
                }
                day += 1;
            }

            return Ok(moment.day() == day);
        }

        if value.contains('-') {
            let mut parts: Vec<String> = value.split('-').map(str::to_owned).collect();
            if parts[0] == "7" {
                parts[0] = "0".to_owned();
            } else if parts[1] == "0" {
                parts[1] = "7".to_owned();
            }
            value = parts.join("-");
        }

        let current = if value.contains('7') {
            weekday.to_monday_one_offset()
        } else {
            weekday.to_sunday_zero_offset()
        };

        self.is_satisfied(i64::from(current), &value)
    }

    fn is_satisfied(self, current: i64, value: &str) -> Check {
        if value.contains('/') {
            return self.is_in_increments_of_ranges(current, value);
        }
        if let Some((start, end)) = value.split_once('-') {
            let start = self.convert_literals(php_trim(start));
            let end = self.convert_literals(php_trim(end));

            return Ok(compare(current, &start) != Ordering::Less && compare(current, &end) != Ordering::Greater);
        }

        Ok(value == "*" || current == php_int(value))
    }

    fn is_in_increments_of_ranges(self, current: i64, value: &str) -> Check {
        let (range, step) = value.split_once('/').unwrap_or((value, "0"));
        let (range, step) = (php_trim(range), php_trim(step));
        if step == "0" {
            return Ok(false);
        }

        let (field_start, field_end) = self.range();
        let range = if range == "*" {
            format!("{field_start}-{field_end}")
        } else {
            range.to_owned()
        };
        let (start, end) = range.split_once('-').unwrap_or((&range, &range));
        let (start, end) = (php_int(start), php_int(end));
        if start < field_start || start > field_end || start > end || end < field_start || end > field_end {
            return Err(Failure::Logic);
        }

        if compare(field_end, step) == Ordering::Less {
            let count = field_end - field_start + 1;

            return Ok(current == field_start + php_int(step) % count);
        }
        if compare(end - start, step) == Ordering::Less {
            return Ok(current == start);
        }

        let step = php_int(step);
        if step <= 0 && start != end {
            return Err(Failure::Fatal(
                "range(): Argument #3 ($step) must be greater than 0 for increasing ranges".to_owned(),
            ));
        }

        Ok((start..=end).contains(&current) && (step <= 0 || (current - start) % step == 0))
    }
}

/// A validated five-field cron expression, read like `dragonmantank/cron-expression`.
pub struct CronExpression {
    parts: [String; 5],
}

impl CronExpression {
    /// Parses an expression or an alias such as `@daily`, failing with the library's message.
    pub fn new(expression: &str) -> Result<Self, String> {
        let lowercase = expression.to_ascii_lowercase();
        let expression = ALIASES
            .iter()
            .find(|(alias, _)| *alias == lowercase)
            .map_or(expression, |(_, expanded)| expanded);
        let parts: Vec<&str> = expression
            .split(PHP_WHITESPACE)
            .filter(|part| !part.is_empty())
            .collect();

        if parts.len() < 5
            || parts[0] == "?"
            || parts[1] == "?"
            || parts[3] == "?"
            || (parts[2] == "?" && parts[4] == "?")
        {
            return Err(format!("{expression} is not a valid CRON expression"));
        }

        for (position, part) in parts.iter().enumerate() {
            let Some(field) = Field::at(position) else {
                return Err(format!("{} is not a valid position", position + 1));
            };
            if !field.validate(part) {
                return Err(format!("Invalid CRON field value {part} at position {position}"));
            }
        }

        Ok(Self {
            parts: [0, 1, 2, 3, 4].map(|position| parts[position].to_owned()),
        })
    }

    /// Whether the expression matches the minute of `now` in `timezone`. An error is a PHP `Error`
    /// that `isDue` lets through.
    pub fn is_due(&self, now: Timestamp, timezone: &tz::TimeZone) -> Result<bool, String> {
        let moment = Moment::new(now, timezone);
        let [minute, hour, day, month, weekday] = &self.parts;

        if day == "*" || weekday == "*" {
            return match self.matches(&moment) {
                Ok(due) => Ok(due),
                Err(Failure::Fatal(message)) => Err(message),
                Err(_) => Ok(false),
            };
        }

        let by_day = Self::split([minute, hour, day, month, "*"]).matches(&moment);
        let by_weekday = Self::split([minute, hour, "*", month, weekday]).matches(&moment);
        let mut due = false;
        for (result, skipped) in [(by_day, day == "?"), (by_weekday, weekday == "?")] {
            match result {
                Ok(matched) => due |= matched && !skipped,
                Err(Failure::Runtime) => {}
                Err(Failure::Logic) => return Ok(false),
                Err(Failure::Fatal(message)) => return Err(message),
            }
        }

        Ok(due)
    }

    fn split(parts: [&str; 5]) -> Self {
        Self {
            parts: parts.map(str::to_owned),
        }
    }

    fn matches(&self, moment: &Moment) -> Check {
        for position in ORDER {
            let part = &self.parts[position];
            if part == "*" {
                continue;
            }
            let Some(field) = Field::at(position) else {
                continue;
            };

            let satisfied = if part.contains(',') {
                let mut satisfied = false;
                for item in part.split(',') {
                    if field.is_satisfied_by(moment, php_trim(item))? {
                        satisfied = true;
                        break;
                    }
                }
                satisfied
            } else {
                field.is_satisfied_by(moment, part)?
            };

            if !satisfied {
                return Ok(false);
            }
        }

        Ok(true)
    }
}

/// Whether a five-part cron expression, or an alias such as `@daily`, is valid.
pub fn is_valid_expression(expression: &str) -> bool {
    CronExpression::new(expression).is_ok()
}

/// The time zone Carbon's `setTimezone` resolves `name` to: an identifier (any case), or an
/// offset such as `+02:00`, `+0200`, `+2` or `2`.
pub fn timezone(name: &str) -> Result<tz::TimeZone, String> {
    if let Some(offset) = fixed_offset(name) {
        return Ok(offset.to_time_zone());
    }

    tz::TimeZone::get(name).map_err(|_| format!("Unknown or bad timezone ({name})"))
}

fn fixed_offset(name: &str) -> Option<tz::Offset> {
    let (sign, digits) = match name.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, name.strip_prefix('+').unwrap_or(name)),
    };
    if digits.is_empty() || digits.len() > 5 {
        return None;
    }

    let (hours, minutes) = match digits.split_once(':') {
        Some((hours, minutes)) if minutes.len() == 2 => (hours, minutes),
        Some(_) => return None,
        None if digits.len() == 4 => digits.split_at(2),
        None => (digits, "0"),
    };
    if hours.is_empty() || hours.len() > 2 || !hours.bytes().chain(minutes.bytes()).all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    let seconds = sign * (hours.parse::<i32>().ok()? * 3600 + minutes.parse::<i32>().ok()? * 60);
    tz::Offset::from_seconds(seconds).ok()
}

/// The weekday closest to `day` within the month, using PHP's overflow of out-of-range days.
fn nearest_weekday(year: i16, month: i8, day: i64) -> Option<civil::Date> {
    let target = overflowing_date(year, i64::from(month), day)?;
    if target.weekday().to_monday_one_offset() < 6 {
        return Some(target);
    }

    let last_day = i64::from(target.days_in_month());
    [-1, 1, -2, 2].into_iter().find_map(|shift| {
        let adjusted = day + shift;
        if adjusted <= 0 || adjusted > last_day {
            return None;
        }

        overflowing_date(year, i64::from(month), adjusted)
            .filter(|date| date.weekday().to_monday_one_offset() < 6 && date.month() == month)
    })
}

fn overflowing_date(year: i16, month: i64, day: i64) -> Option<civil::Date> {
    let first = civil::Date::new(year, i8::try_from(month).ok()?, 1).ok()?;

    first.checked_add(Span::new().try_days(day - 1).ok()?).ok()
}

/// PHP 8's comparison of an integer with a string: numeric strings compare as numbers, any
/// other string compares with the integer's text.
fn compare(number: i64, text: &str) -> Ordering {
    if is_numeric(text) {
        let other: f64 = php_trim_whitespace(text).parse().unwrap_or_default();

        return (number as f64).partial_cmp(&other).unwrap_or(Ordering::Equal);
    }

    number.to_string().as_str().cmp(text)
}

/// PHP's `(int)` cast of a string: its leading number, or 0.
fn php_int(text: &str) -> i64 {
    let trimmed = text.trim_start_matches(PHP_WHITESPACE);
    trimmed
        .char_indices()
        .map(|(index, character)| index + character.len_utf8())
        .rev()
        .find_map(|end| to_int(&trimmed[..end]))
        .unwrap_or(0)
}

fn php_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

fn php_trim_whitespace(text: &str) -> &str {
    text.trim_matches(PHP_WHITESPACE)
}

fn is_numeric(value: &str) -> bool {
    coerce::is_numeric(&Value::String(value.to_owned()))
}

fn to_int(value: &str) -> Option<i64> {
    coerce::to_int(&Value::String(value.to_owned()))
}

/// PHP's `FILTER_VALIDATE_INT`: an optionally signed integer without leading zeros.
fn filter_int(value: &str) -> Option<i64> {
    let value = value.trim_matches([' ', '\t', '\n', '\r', '\x0B', '\0']);
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    if digits.is_empty()
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
        || (digits.len() > 1 && digits.starts_with('0'))
    {
        return None;
    }

    value.parse().ok()
}
