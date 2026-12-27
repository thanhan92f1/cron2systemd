//! Convert crontab entries into systemd `.service` + `.timer` unit pairs.
//!
//! The crate has three layers:
//!
//! * [`Schedule`] parses the five cron time fields (or an `@keyword`) and
//!   translates them into systemd `OnCalendar=` expressions, keeping cron's
//!   semantics, including the rule that a job runs when *either* the
//!   day-of-month or the day-of-week matches if both are restricted;
//! * [`parse`] reads a whole crontab (per-user or system format, environment
//!   assignments, comments, `%` handling);
//! * [`convert`] turns the parsed entries into unit files.
//!
//! ```
//! use cron2systemd::{convert, parse, Flavor, Options, Schedule};
//!
//! let schedule: Schedule = "*/15 9-17 * * 1-5".parse().unwrap();
//! assert_eq!(schedule.on_calendar(), vec!["Mon..Fri *-*-* 09..17:00/15:00"]);
//!
//! let crontab = parse("30 2 * * * /usr/local/bin/backup\n", Flavor::User).unwrap();
//! let units = convert(&crontab, &Options::default()).units;
//! assert_eq!(units[1].name, "cron-01-backup.timer");
//! assert!(units[1].contents.contains("OnCalendar=*-*-* 02:30:00\n"));
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod crontab;
pub mod schedule;
pub mod units;

pub use crontab::{parse, Crontab, Entry, Flavor, ParseError, Timing};
pub use schedule::{Schedule, ScheduleError};
pub use units::{convert, Conversion, Options, UnitFile, Warning};
