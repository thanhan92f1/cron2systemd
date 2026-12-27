//! Cross-checks translations against systemd itself.
//!
//! For every expression the generated `OnCalendar=` values are fed to
//! `systemd-analyze calendar --iterations=N`. Every elapse time systemd
//! reports must match the cron schedule, and no minute between two
//! consecutive elapses may match it (so nothing is skipped).
//!
//! The test needs systemd and only runs when `CRON2SYSTEMD_SYSTEMD_ANALYZE`
//! is set (CI sets it on Linux).

use std::process::Command;

use cron2systemd::Schedule;

const ITERATIONS: usize = 12;

const EXPRESSIONS: &[&str] = &[
    "* * * * *",
    "30 2 * * *",
    "*/15 * * * *",
    "*/7 * * * *",
    "5-59/10 * * * *",
    "0-30/10 * * * *",
    "1,2,3,5 * * * *",
    "0 9-17 * * *",
    "0 8-10,14-16 * * *",
    "0 */6 * * *",
    "0 1/6 * * *",
    "*/20 */8 * * *",
    "0 0 */2 * *",
    "0 0 1,15 * *",
    "0 0 1 */3 *",
    "0 0 1 jan,jul *",
    "0 0 * jan-mar *",
    "59 23 31 12 *",
    "0 0 * * 0",
    "0 0 * * 7",
    "0 0 * * 1-5",
    "0 0 * * sat,sun",
    "0 0 * * 5-7",
    "0 0 * * */2",
    "0 0 * * 1-5/2",
    "0 0 1 * 1",
    "0 0 1-7 * 1",
    "0 12 1,15 * mon,fri",
    "30 4 1 jan,jul sun",
    "0 0 */2 * 1",
    "0 0 1 * */2",
    "0 0 13 * 5",
    "0 0 29 2 *",
    "@hourly",
    "@daily",
    "@weekly",
    "@monthly",
    "@yearly",
];

#[test]
fn systemd_agrees_with_cron_semantics() {
    if std::env::var("CRON2SYSTEMD_SYSTEMD_ANALYZE").as_deref() != Ok("1") {
        eprintln!("skipping: set CRON2SYSTEMD_SYSTEMD_ANALYZE=1 to run (needs systemd-analyze)");
        return;
    }
    for expression in EXPRESSIONS {
        let schedule = Schedule::parse(expression).expect("expression parses");
        let mut elapses = Vec::new();
        for calendar in schedule.on_calendar() {
            elapses.extend(systemd_elapses(&calendar, expression));
        }
        elapses.sort_unstable();
        elapses.dedup();
        // The first N elapses of a union are among the first N of each part.
        elapses.truncate(ITERATIONS);
        assert!(
            elapses.len() >= 2,
            "systemd reported fewer than two elapses for `{expression}`"
        );
        for &minute in &elapses {
            assert!(
                cron_matches(&schedule, minute),
                "systemd fires at {} for `{expression}`, but cron would not",
                format_minute(minute)
            );
        }
        for pair in elapses.windows(2) {
            for minute in pair[0] + 1..pair[1] {
                assert!(
                    !cron_matches(&schedule, minute),
                    "cron fires at {} for `{expression}`, but systemd skips it",
                    format_minute(minute)
                );
            }
        }
    }
}

/// Runs systemd-analyze and returns the elapse times as minutes since the Unix epoch (UTC).
fn systemd_elapses(calendar: &str, expression: &str) -> Vec<i64> {
    let output = Command::new("systemd-analyze")
        .arg("calendar")
        .arg(format!("--iterations={ITERATIONS}"))
        .arg(calendar)
        .env("TZ", "UTC")
        .output()
        .expect("failed to run systemd-analyze");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "systemd-analyze rejected `{calendar}` (from `{expression}`): {}{}",
        stdout,
        String::from_utf8_lossy(&output.stderr)
    );
    let mut minutes = Vec::new();
    for line in stdout.lines() {
        let line = line.trim();
        if line.starts_with("Original form") || line.starts_with("Normalized form") {
            continue;
        }
        // e.g. "Next elapse: Mon 2026-12-28 02:30:00 UTC" or "Iter. #2: ..."
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if let Some(pair) = tokens
            .windows(2)
            .find(|pair| is_date(pair[0]) && is_time(pair[1]))
        {
            minutes.push(parse_timestamp(pair[0], pair[1]));
        }
    }
    assert!(
        !minutes.is_empty(),
        "no elapse times found for `{calendar}` in systemd-analyze output:\n{stdout}"
    );
    minutes
}

fn is_date(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
}

fn is_time(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() == 8
        && bytes[2] == b':'
        && bytes[5] == b':'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 2 || i == 5 || b.is_ascii_digit())
}

fn parse_timestamp(date: &str, time: &str) -> i64 {
    let date: Vec<i64> = date
        .split('-')
        .map(|p| p.parse().expect("date part"))
        .collect();
    let time: Vec<i64> = time
        .split(':')
        .map(|p| p.parse().expect("time part"))
        .collect();
    assert_eq!(date.len(), 3, "date {date:?}");
    assert_eq!(time.len(), 3, "time {time:?}");
    assert_eq!(time[2], 0, "timers must fire on whole minutes");
    days_from_civil(date[0], date[1], date[2]) * 1440 + time[0] * 60 + time[1]
}

fn cron_matches(schedule: &Schedule, minute: i64) -> bool {
    let days = minute.div_euclid(1440);
    let of_day = minute.rem_euclid(1440);
    let (_, month, day) = civil_from_days(days);
    // 1970-01-01 was a Thursday (weekday 4 when Sunday = 0).
    let weekday = (days + 4).rem_euclid(7);
    schedule.matches(
        (of_day % 60) as u32,
        (of_day / 60) as u32,
        day as u32,
        month as u32,
        weekday as u32,
    )
}

fn format_minute(minute: i64) -> String {
    let days = minute.div_euclid(1440);
    let of_day = minute.rem_euclid(1440);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        of_day / 60,
        of_day % 60
    )
}

/// Days since 1970-01-01 for a proleptic Gregorian date (H. Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Inverse of [`days_from_civil`].
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[test]
fn civil_date_helpers_round_trip() {
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    assert_eq!(civil_from_days(11_017), (2000, 3, 1));
    for days in (-1000..40_000).step_by(37) {
        let (y, m, d) = civil_from_days(days);
        assert_eq!(days_from_civil(y, m, d), days);
    }
    // 2026-12-27 is a Sunday.
    let sunday = days_from_civil(2026, 12, 27);
    assert_eq!((sunday + 4).rem_euclid(7), 0);
}
