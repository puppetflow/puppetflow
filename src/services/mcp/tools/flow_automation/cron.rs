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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Minute,
    Hour,
    DayOfMonth,
    Month,
    DayOfWeek,
}

impl Field {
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
}

/// Whether a five-part cron expression, or an alias such as `@daily`, is valid.
pub fn is_valid_expression(expression: &str) -> bool {
    let lowercase = expression.to_ascii_lowercase();
    let expression = ALIASES
        .iter()
        .find(|(alias, _)| *alias == lowercase)
        .map_or(expression, |(_, expanded)| expanded);
    let parts: Vec<&str> = expression
        .split([' ', '\t', '\n', '\r', '\x0B', '\x0C'])
        .filter(|part| !part.is_empty())
        .collect();

    if parts.len() < 5 || parts[0] == "?" || parts[1] == "?" || parts[3] == "?" || (parts[2] == "?" && parts[4] == "?")
    {
        return false;
    }

    parts.iter().enumerate().all(|(position, part)| {
        let field = match position {
            0 => Field::Minute,
            1 => Field::Hour,
            2 => Field::DayOfMonth,
            3 => Field::Month,
            4 => Field::DayOfWeek,
            _ => return false,
        };
        field.validate(part)
    })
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
