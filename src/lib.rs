//! Convert crontab entries into systemd `.service` + `.timer` unit pairs.
//!
//! The [`Schedule`] type parses the five cron time fields (or an `@keyword`)
//! and translates them into systemd `OnCalendar=` expressions, keeping cron's
//! semantics, including the rule that a job runs when *either* the
//! day-of-month or the day-of-week matches if both are restricted.
//!
//! ```
//! use cron2systemd::Schedule;
//!
//! let schedule: Schedule = "*/15 9-17 * * 1-5".parse().unwrap();
//! assert_eq!(schedule.on_calendar(), vec!["Mon..Fri *-*-* 09..17:00/15:00"]);
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod schedule;

pub use schedule::{Schedule, ScheduleError};
