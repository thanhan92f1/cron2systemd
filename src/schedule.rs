//! Cron schedule expressions and their translation to systemd `OnCalendar=` values.
//!
//! A [`Schedule`] is parsed from the five classic cron fields (or an `@keyword`)
//! and keeps the set of matching values for every field. Translation to
//! `OnCalendar=` works from those sets, so lists, ranges, steps and names are
//! all normalised before rendering.

use std::error::Error;
use std::fmt;
use std::str::FromStr;

/// Error returned when a cron schedule cannot be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleError {
    message: String,
}

impl ScheduleError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ScheduleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for ScheduleError {}

const MONTH_NAMES: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAY_NAMES: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const SYSTEMD_WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
/// Longest possible length of each month (February counts leap years).
const DAYS_IN_MONTH: [u32; 12] = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Minute,
    Hour,
    DayOfMonth,
    Month,
    DayOfWeek,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Minute => "minute",
            Kind::Hour => "hour",
            Kind::DayOfMonth => "day-of-month",
            Kind::Month => "month",
            Kind::DayOfWeek => "day-of-week",
        }
    }

    /// Inclusive bounds accepted by the cron syntax (day-of-week allows 7 for Sunday).
    fn bounds(self) -> (u32, u32) {
        match self {
            Kind::Minute => (0, 59),
            Kind::Hour => (0, 23),
            Kind::DayOfMonth => (1, 31),
            Kind::Month => (1, 12),
            Kind::DayOfWeek => (0, 7),
        }
    }

    /// Bit mask with every distinct value of the field set.
    fn full_mask(self) -> u64 {
        let (lo, hi) = match self {
            Kind::DayOfWeek => (0, 6),
            other => other.bounds(),
        };
        ((1u64 << (hi + 1)) - 1) & !((1u64 << lo) - 1)
    }

    fn parse_value(self, text: &str) -> Result<u32, ScheduleError> {
        let (lo, hi) = self.bounds();
        let value = if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
            text.parse::<u32>().unwrap_or(u32::MAX)
        } else {
            let names: &[&str] = match self {
                Kind::Month => &MONTH_NAMES,
                Kind::DayOfWeek => &WEEKDAY_NAMES,
                _ => &[],
            };
            let lower = text.to_ascii_lowercase();
            match names.iter().position(|name| *name == lower) {
                Some(index) if self == Kind::Month => index as u32 + 1,
                Some(index) => index as u32,
                None => {
                    return Err(ScheduleError::new(format!(
                        "invalid {} value `{}`",
                        self.label(),
                        text
                    )))
                }
            }
        };
        if !(lo..=hi).contains(&value) {
            return Err(ScheduleError::new(format!(
                "{} value `{}` is out of range {}-{}",
                self.label(),
                text,
                lo,
                hi
            )));
        }
        Ok(value)
    }
}

/// The set of values one cron field matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Field {
    mask: u64,
    /// Whether the field text started with `*`. Vixie cron (and its
    /// descendants) only apply the day-of-month/day-of-week OR rule when
    /// neither day field starts with `*`.
    star: bool,
}

impl Field {
    fn all(kind: Kind) -> Self {
        Field {
            mask: kind.full_mask(),
            star: true,
        }
    }

    fn parse(kind: Kind, text: &str) -> Result<Self, ScheduleError> {
        if is_quartz_extension(text) {
            return Err(ScheduleError::new(format!(
                "{} field `{}` uses Quartz-style `L`, `W`, `#` or `?`, which cron does not support",
                kind.label(),
                text
            )));
        }
        let (lo, hi) = kind.bounds();
        let mut mask = 0u64;
        for item in text.split(',') {
            if item.is_empty() {
                return Err(ScheduleError::new(format!(
                    "empty list item in {} field `{}`",
                    kind.label(),
                    text
                )));
            }
            let (range, step) = match item.split_once('/') {
                Some((range, step_text)) => {
                    let step = step_text
                        .parse::<u32>()
                        .ok()
                        .filter(|step| *step > 0)
                        .ok_or_else(|| {
                            ScheduleError::new(format!(
                                "invalid step `{}` in {} field `{}`",
                                step_text,
                                kind.label(),
                                text
                            ))
                        })?;
                    (range, Some(step))
                }
                None => (item, None),
            };
            let (start, end) = if range == "*" {
                (lo, hi)
            } else if let Some((first, last)) = range.split_once('-') {
                let first = kind.parse_value(first)?;
                let last = kind.parse_value(last)?;
                if first > last {
                    return Err(ScheduleError::new(format!(
                        "range `{}` in {} field is backwards (wrap-around ranges are not supported)",
                        range,
                        kind.label()
                    )));
                }
                (first, last)
            } else {
                let value = kind.parse_value(range)?;
                // `N/step` is accepted by cronie and friends as `N-max/step`.
                if step.is_some() {
                    (value, hi)
                } else {
                    (value, value)
                }
            };
            let step = step.unwrap_or(1);
            let mut value = start;
            while value <= end {
                mask |= 1u64 << value;
                value = match value.checked_add(step) {
                    Some(next) => next,
                    None => break,
                };
            }
        }
        if kind == Kind::DayOfWeek && mask & (1 << 7) != 0 {
            // 7 is an alias for Sunday.
            mask = (mask & !(1 << 7)) | 1;
        }
        Ok(Field {
            mask,
            star: text.starts_with('*'),
        })
    }

    fn contains(self, value: u32) -> bool {
        value < 64 && self.mask & (1u64 << value) != 0
    }

    fn is_full(self, kind: Kind) -> bool {
        self.mask == kind.full_mask()
    }

    fn values(self) -> Vec<u32> {
        (0..64).filter(|value| self.contains(*value)).collect()
    }
}

fn is_quartz_extension(text: &str) -> bool {
    if text.contains('?') || text.contains('#') || text == "L" || text == "LW" {
        return true;
    }
    match text.strip_suffix('L').or_else(|| text.strip_suffix('W')) {
        Some(prefix) => !prefix.is_empty() && prefix.bytes().all(|b| b.is_ascii_digit()),
        None => false,
    }
}

fn keyword_fields(keyword: &str) -> Result<[&'static str; 5], ScheduleError> {
    match keyword.to_ascii_lowercase().as_str() {
        "yearly" | "annually" => Ok(["0", "0", "1", "1", "*"]),
        "monthly" => Ok(["0", "0", "1", "*", "*"]),
        "weekly" => Ok(["0", "0", "*", "*", "0"]),
        "daily" | "midnight" => Ok(["0", "0", "*", "*", "*"]),
        "hourly" => Ok(["0", "*", "*", "*", "*"]),
        "reboot" => Err(ScheduleError::new(
            "`@reboot` is not a calendar schedule; it runs once when cron starts",
        )),
        _ => Err(ScheduleError::new(format!(
            "unknown schedule keyword `@{keyword}` (expected @yearly, @annually, @monthly, @weekly, @daily, @midnight, @hourly or @reboot)"
        ))),
    }
}

/// A parsed cron schedule (the five time fields of a crontab line).
///
/// ```
/// use cron2systemd::Schedule;
///
/// let schedule: Schedule = "0 0 1 * mon".parse().unwrap();
/// // cron runs this on the 1st *or* on Mondays, so two expressions are needed.
/// assert_eq!(
///     schedule.on_calendar(),
///     vec!["*-*-01 00:00:00", "Mon *-*-* 00:00:00"]
/// );
/// assert!(schedule.uses_or_semantics());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    minute: Field,
    hour: Field,
    day_of_month: Field,
    month: Field,
    day_of_week: Field,
}

impl Schedule {
    /// Parses five whitespace-separated cron fields or one of the keywords
    /// `@yearly`, `@annually`, `@monthly`, `@weekly`, `@daily`, `@midnight`
    /// and `@hourly`.
    ///
    /// Supported field syntax: `*`, numbers, ranges (`1-5`), lists (`1,3,5`),
    /// steps (`*/15`, `0-30/10`, `5/10`) and English month and weekday
    /// names (`jan`, `Mon`; case-insensitive). Day-of-week accepts both `0`
    /// and `7` for Sunday.
    ///
    /// # Errors
    ///
    /// Returns an error for a wrong number of fields, out-of-range values,
    /// backwards ranges, zero steps, unknown names, `@reboot` (which is not a
    /// calendar event) and Quartz extensions such as `L`, `W`, `#` and `?`.
    pub fn parse(expression: &str) -> Result<Self, ScheduleError> {
        let expression = expression.trim();
        if let Some(keyword) = expression.strip_prefix('@') {
            return Self::from_fields(keyword_fields(keyword)?);
        }
        let fields: Vec<&str> = expression.split_whitespace().collect();
        match fields.as_slice() {
            [minute, hour, dom, month, dow] => {
                Self::from_fields([*minute, *hour, *dom, *month, *dow])
            }
            _ => Err(ScheduleError::new(format!(
                "expected 5 fields (minute hour day-of-month month day-of-week), found {}",
                fields.len()
            ))),
        }
    }

    fn from_fields(fields: [&str; 5]) -> Result<Self, ScheduleError> {
        Ok(Schedule {
            minute: Field::parse(Kind::Minute, fields[0])?,
            hour: Field::parse(Kind::Hour, fields[1])?,
            day_of_month: Field::parse(Kind::DayOfMonth, fields[2])?,
            month: Field::parse(Kind::Month, fields[3])?,
            day_of_week: Field::parse(Kind::DayOfWeek, fields[4])?,
        })
    }

    /// Returns `true` when cron's day-of-month/day-of-week OR rule applies
    /// and changes the result: both day fields are restricted (neither starts
    /// with `*`) and neither covers every day. Such schedules need more than
    /// one `OnCalendar=` expression, because systemd ANDs all components of a
    /// single expression.
    pub fn uses_or_semantics(&self) -> bool {
        !self.day_of_month.star
            && !self.day_of_week.star
            && !self.day_of_month.is_full(Kind::DayOfMonth)
            && !self.day_of_week.is_full(Kind::DayOfWeek)
    }

    /// Returns `true` when the schedule can never fire, for example
    /// `0 0 30 2 *` (February 30th).
    pub fn never_matches(&self) -> bool {
        if !self.day_of_month.star && !self.day_of_week.star {
            // OR semantics: the weekday alone always fires eventually.
            return false;
        }
        !(1..=12u32).any(|month| {
            self.month.contains(month)
                && (1..=DAYS_IN_MONTH[(month - 1) as usize])
                    .any(|day| self.day_of_month.contains(day))
        })
    }

    /// Returns whether cron would run the job at the given wall-clock minute.
    ///
    /// `day` is the day of the month (1-31), `month` is 1-12 and `weekday`
    /// counts from Sunday = 0 (7 is accepted as Sunday too).
    pub fn matches(&self, minute: u32, hour: u32, day: u32, month: u32, weekday: u32) -> bool {
        if !(self.minute.contains(minute) && self.hour.contains(hour) && self.month.contains(month))
        {
            return false;
        }
        let day_matches = self.day_of_month.contains(day);
        let weekday_matches = self.day_of_week.contains(weekday % 7);
        if self.day_of_month.star || self.day_of_week.star {
            day_matches && weekday_matches
        } else {
            day_matches || weekday_matches
        }
    }

    /// Translates the schedule into one or more systemd `OnCalendar=` values.
    ///
    /// A timer elapses when *any* of its `OnCalendar=` lines matches, so the
    /// returned expressions must all be added to the same `[Timer]` section.
    /// More than one expression is returned only when
    /// [`uses_or_semantics`](Self::uses_or_semantics) is `true`.
    pub fn on_calendar(&self) -> Vec<String> {
        let time = format!(
            "{}:{}:00",
            render_numeric(self.hour, Kind::Hour),
            render_numeric(self.minute, Kind::Minute)
        );
        let month = render_numeric(self.month, Kind::Month);
        let all_days = Field::all(Kind::DayOfMonth);
        let all_weekdays = Field::all(Kind::DayOfWeek);
        let day_specs = if !self.day_of_month.star && !self.day_of_week.star {
            if self.uses_or_semantics() {
                vec![
                    (self.day_of_month, all_weekdays),
                    (all_days, self.day_of_week),
                ]
            } else {
                // One day field covers every day, so the OR covers every day.
                vec![(all_days, all_weekdays)]
            }
        } else {
            vec![(self.day_of_month, self.day_of_week)]
        };
        day_specs
            .into_iter()
            .map(|(day_of_month, day_of_week)| {
                let date = format!(
                    "*-{}-{}",
                    month,
                    render_numeric(day_of_month, Kind::DayOfMonth)
                );
                if day_of_week.is_full(Kind::DayOfWeek) {
                    format!("{date} {time}")
                } else {
                    format!("{} {date} {time}", render_weekdays(day_of_week))
                }
            })
            .collect()
    }
}

impl FromStr for Schedule {
    type Err = ScheduleError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Schedule::parse(s)
    }
}

/// Renders a numeric field: `*`, `start/step`, ranges (`a..b`) and lists.
fn render_numeric(field: Field, kind: Kind) -> String {
    if field.is_full(kind) {
        return "*".to_string();
    }
    let (_, max) = kind.bounds();
    let values = field.values();
    if values.len() >= 3 {
        if let Some(step) = progression_step(&values) {
            // systemd's `start/step` repeats up to the end of the range, so it
            // is only equivalent when the progression runs to the end.
            if values[values.len() - 1] + step > max {
                return format!("{:02}/{}", values[0], step);
            }
        }
    }
    join_runs(&values, |value| format!("{value:02}"))
}

/// Renders weekdays in Monday-first order so that common sets read as
/// `Mon..Fri` or `Sat,Sun`.
fn render_weekdays(field: Field) -> String {
    let positions: Vec<u32> = (0..7u32).filter(|i| field.contains((i + 1) % 7)).collect();
    join_runs(&positions, |i| {
        SYSTEMD_WEEKDAYS[((i + 1) % 7) as usize].to_string()
    })
}

fn progression_step(values: &[u32]) -> Option<u32> {
    let step = values.get(1)? - values[0];
    (step > 1 && values.windows(2).all(|pair| pair[1] - pair[0] == step)).then_some(step)
}

/// Joins sorted values, collapsing runs of three or more into `a..b`.
fn join_runs(values: &[u32], render: impl Fn(u32) -> String) -> String {
    let mut parts = Vec::new();
    let mut start = 0;
    while start < values.len() {
        let mut end = start;
        while end + 1 < values.len() && values[end + 1] == values[end] + 1 {
            end += 1;
        }
        if end - start >= 2 {
            parts.push(format!(
                "{}..{}",
                render(values[start]),
                render(values[end])
            ));
        } else {
            parts.extend(values[start..=end].iter().map(|value| render(*value)));
        }
        start = end + 1;
    }
    parts.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calendars(expression: &str) -> Vec<String> {
        Schedule::parse(expression)
            .unwrap_or_else(|e| panic!("`{expression}` should parse: {e}"))
            .on_calendar()
    }

    #[test]
    fn translates_expressions() {
        let cases: &[(&str, &[&str])] = &[
            // minutes and hours
            ("* * * * *", &["*-*-* *:*:00"]),
            ("0 * * * *", &["*-*-* *:00:00"]),
            ("30 2 * * *", &["*-*-* 02:30:00"]),
            ("59 23 * * *", &["*-*-* 23:59:00"]),
            ("*/15 * * * *", &["*-*-* *:00/15:00"]),
            ("*/7 * * * *", &["*-*-* *:00/7:00"]),
            ("5-59/10 * * * *", &["*-*-* *:05/10:00"]),
            ("5/10 * * * *", &["*-*-* *:05/10:00"]),
            ("0-30/10 * * * *", &["*-*-* *:00,10,20,30:00"]),
            ("0,30 * * * *", &["*-*-* *:00,30:00"]),
            ("1,2,3,5 * * * *", &["*-*-* *:01..03,05:00"]),
            ("0-59 * * * *", &["*-*-* *:*:00"]),
            ("*/1 * * * *", &["*-*-* *:*:00"]),
            ("0 9-17 * * *", &["*-*-* 09..17:00:00"]),
            ("0 9,10 * * *", &["*-*-* 09,10:00:00"]),
            ("0 8-10,14-16 * * *", &["*-*-* 08..10,14..16:00:00"]),
            ("0 */6 * * *", &["*-*-* 00/6:00:00"]),
            ("0 1/6 * * *", &["*-*-* 01/6:00:00"]),
            ("*/20 */8 * * *", &["*-*-* 00/8:00/20:00"]),
            ("15 3,9-11 * * *", &["*-*-* 03,09..11:15:00"]),
            // day of month and month
            ("0 0 1 * *", &["*-*-01 00:00:00"]),
            ("0 0 */2 * *", &["*-*-01/2 00:00:00"]),
            ("0 0 1,15 * *", &["*-*-01,15 00:00:00"]),
            ("0 0 1 1 *", &["*-01-01 00:00:00"]),
            ("0 0 1 */3 *", &["*-01/3-01 00:00:00"]),
            ("0 0 1 jan,jul *", &["*-01,07-01 00:00:00"]),
            ("0 0 * JAN-MAR *", &["*-01..03-* 00:00:00"]),
            ("59 23 31 12 *", &["*-12-31 23:59:00"]),
            ("0 0 30 2 *", &["*-02-30 00:00:00"]),
            // day of week
            ("0 0 * * 0", &["Sun *-*-* 00:00:00"]),
            ("0 0 * * 7", &["Sun *-*-* 00:00:00"]),
            ("0 0 * * 1-5", &["Mon..Fri *-*-* 00:00:00"]),
            ("0 0 * * mon-fri", &["Mon..Fri *-*-* 00:00:00"]),
            ("0 0 * * MON-Fri", &["Mon..Fri *-*-* 00:00:00"]),
            ("0 0 * * 1,2,3", &["Mon..Wed *-*-* 00:00:00"]),
            ("0 0 * * sat,sun", &["Sat,Sun *-*-* 00:00:00"]),
            ("0 0 * * 0,6", &["Sat,Sun *-*-* 00:00:00"]),
            ("0 0 * * 5-7", &["Fri..Sun *-*-* 00:00:00"]),
            ("0 0 * * 0-6", &["*-*-* 00:00:00"]),
            ("0 0 * * 0-7", &["*-*-* 00:00:00"]),
            ("0 0 * * */2", &["Tue,Thu,Sat,Sun *-*-* 00:00:00"]),
            ("0 0 * * 1-5/2", &["Mon,Wed,Fri *-*-* 00:00:00"]),
            // day-of-month + day-of-week interplay
            ("0 0 1 * 1", &["*-*-01 00:00:00", "Mon *-*-* 00:00:00"]),
            (
                "0 0 1-7 * 1",
                &["*-*-01..07 00:00:00", "Mon *-*-* 00:00:00"],
            ),
            (
                "0 12 1,15 * mon,fri",
                &["*-*-01,15 12:00:00", "Mon,Fri *-*-* 12:00:00"],
            ),
            (
                "30 4 1 jan,jul sun",
                &["*-01,07-01 04:30:00", "Sun *-01,07-* 04:30:00"],
            ),
            ("0 0 */2 * 1", &["Mon *-*-01/2 00:00:00"]),
            ("0 0 1 * */2", &["Tue,Thu,Sat,Sun *-*-01 00:00:00"]),
            ("0 0 1-31 * 1", &["*-*-* 00:00:00"]),
            ("0 0 1 * 0-6", &["*-*-* 00:00:00"]),
            // keywords
            ("@hourly", &["*-*-* *:00:00"]),
            ("@daily", &["*-*-* 00:00:00"]),
            ("@midnight", &["*-*-* 00:00:00"]),
            ("@weekly", &["Sun *-*-* 00:00:00"]),
            ("@monthly", &["*-*-01 00:00:00"]),
            ("@yearly", &["*-01-01 00:00:00"]),
            ("@annually", &["*-01-01 00:00:00"]),
            ("@DAILY", &["*-*-* 00:00:00"]),
            // whitespace
            ("  0   5\t* * *  ", &["*-*-* 05:00:00"]),
        ];
        for (expression, expected) in cases {
            assert_eq!(
                calendars(expression),
                expected.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                "translation of `{expression}`"
            );
        }
    }

    #[test]
    fn rejects_invalid_expressions() {
        let cases: &[(&str, &str)] = &[
            ("", "expected 5 fields"),
            ("* * * *", "expected 5 fields"),
            ("* * * * * *", "expected 5 fields"),
            ("60 * * * *", "minute value `60` is out of range 0-59"),
            ("* 24 * * *", "hour value `24` is out of range 0-23"),
            ("* * 0 * *", "day-of-month value `0` is out of range 1-31"),
            ("* * 32 * *", "out of range"),
            ("* * * 0 *", "month value `0` is out of range 1-12"),
            ("* * * 13 *", "out of range"),
            ("* * * * 8", "day-of-week value `8` is out of range 0-7"),
            ("99999999999 * * * *", "out of range"),
            ("*/0 * * * *", "invalid step `0`"),
            ("*/ * * * *", "invalid step ``"),
            ("*/x * * * *", "invalid step `x`"),
            ("5-1 * * * *", "backwards"),
            ("* * * * fri-mon", "backwards"),
            ("a * * * *", "invalid minute value `a`"),
            ("jan * * * *", "invalid minute value `jan`"),
            ("* * * foo *", "invalid month value `foo`"),
            ("* * * * mon-foo", "invalid day-of-week value `foo`"),
            ("* * * mon *", "invalid month value `mon`"),
            ("1- * * * *", "invalid minute value ``"),
            ("-1 * * * *", "invalid minute value ``"),
            ("1,,2 * * * *", "empty list item"),
            ("1, * * * *", "empty list item"),
            ("* * L * *", "Quartz"),
            ("* * 15W * *", "Quartz"),
            ("* * LW * *", "Quartz"),
            ("* * * * 5L", "Quartz"),
            ("* * * * 1#2", "Quartz"),
            ("* * ? * *", "Quartz"),
            ("@reboot", "not a calendar schedule"),
            ("@fortnightly", "unknown schedule keyword `@fortnightly`"),
            ("@", "unknown schedule keyword"),
        ];
        for (expression, needle) in cases {
            match Schedule::parse(expression) {
                Ok(schedule) => panic!("`{expression}` should be rejected, got {schedule:?}"),
                Err(error) => assert!(
                    error.to_string().contains(needle),
                    "error for `{expression}` was `{error}`, expected it to contain `{needle}`"
                ),
            }
        }
    }

    #[test]
    fn month_names_are_not_mistaken_for_quartz() {
        assert_eq!(calendars("0 0 1 jul *"), vec!["*-07-01 00:00:00"]);
        assert_eq!(calendars("0 0 1 Jul,AUG *"), vec!["*-07,08-01 00:00:00"]);
    }

    #[test]
    fn or_semantics_detection() {
        let cases = [
            ("0 0 1 * 1", true),
            ("0 0 1-7 * mon", true),
            ("0 0 * * 1", false),
            ("0 0 1 * *", false),
            ("0 0 */2 * 1", false),
            ("0 0 1 * */2", false),
            ("0 0 1-31 * 1", false),
            ("0 0 1 * 0-7", false),
            ("@weekly", false),
        ];
        for (expression, expected) in cases {
            let schedule = Schedule::parse(expression).unwrap();
            assert_eq!(schedule.uses_or_semantics(), expected, "{expression}");
            assert_eq!(schedule.on_calendar().len() > 1, expected, "{expression}");
        }
    }

    #[test]
    fn matches_follows_vixie_cron_rules() {
        // OR: the 1st of the month or any Monday.
        let or = Schedule::parse("0 0 1 * 1").unwrap();
        assert!(or.matches(0, 0, 1, 5, 3));
        assert!(or.matches(0, 0, 2, 5, 1));
        assert!(!or.matches(0, 0, 2, 5, 2));
        assert!(!or.matches(1, 0, 1, 5, 3));

        // AND, because the day-of-month field starts with `*`.
        let and = Schedule::parse("0 0 */2 * 1").unwrap();
        assert!(and.matches(0, 0, 3, 1, 1));
        assert!(!and.matches(0, 0, 2, 1, 1));
        assert!(!and.matches(0, 0, 3, 1, 2));

        // Sunday as 0 or 7.
        let sunday = Schedule::parse("0 0 * * 7").unwrap();
        assert!(sunday.matches(0, 0, 10, 3, 0));
        assert!(sunday.matches(0, 0, 10, 3, 7));
        assert!(!sunday.matches(0, 0, 10, 3, 6));

        let business = Schedule::parse("*/15 9-17 * jan-jun mon-fri").unwrap();
        assert!(business.matches(45, 17, 30, 6, 5));
        assert!(!business.matches(50, 17, 30, 6, 5));
        assert!(!business.matches(45, 18, 30, 6, 5));
        assert!(!business.matches(45, 17, 30, 7, 5));
        assert!(!business.matches(45, 17, 30, 6, 6));
    }

    #[test]
    fn detects_schedules_that_never_fire() {
        let cases = [
            ("0 0 30 2 *", true),
            ("0 0 31 4,6,9,11 *", true),
            ("0 0 30,31 feb *", true),
            ("0 0 30 2 */2", true),
            ("0 0 29 2 *", false),
            ("0 0 31 1-3 *", false),
            ("0 0 30 2 1", false),
            ("0 0 * 2 *", false),
            ("@yearly", false),
        ];
        for (expression, expected) in cases {
            assert_eq!(
                Schedule::parse(expression).unwrap().never_matches(),
                expected,
                "{expression}"
            );
        }
    }

    #[test]
    fn from_str_matches_parse() {
        let parsed: Schedule = "*/5 * * * *".parse().unwrap();
        assert_eq!(parsed, Schedule::parse("*/5 * * * *").unwrap());
        assert!("nope".parse::<Schedule>().is_err());
    }

    #[test]
    fn join_runs_collapses_only_long_runs() {
        let render = |v: u32| v.to_string();
        assert_eq!(join_runs(&[], render), "");
        assert_eq!(join_runs(&[1], render), "1");
        assert_eq!(join_runs(&[1, 2], render), "1,2");
        assert_eq!(join_runs(&[1, 2, 3], render), "1..3");
        assert_eq!(
            join_runs(&[1, 2, 3, 7, 9, 10, 11, 12], render),
            "1..3,7,9..12"
        );
    }
}
