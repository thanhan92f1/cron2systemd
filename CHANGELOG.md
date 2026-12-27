# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `Schedule`: cron expression parser (lists, ranges, steps, month and weekday
  names, `@keywords`) with translation to systemd `OnCalendar=` values,
  including cron's day-of-month/day-of-week OR rule.
- `cron2systemd explain` subcommand.
- `cron2systemd convert`: reads a per-user or system crontab (file or stdin)
  and prints or writes `.service` + `.timer` pairs; options `--output-dir`,
  `--dry-run`, `--force`, `--prefix`, `--persistent`, `--randomized-delay`,
  `--accuracy`, `--working-dir`, `--reboot-delay` and `--strict`.
- Environment assignments become `Environment=` lines, `SHELL` selects the
  shell, `CRON_TZ` is appended to `OnCalendar=`, `MAILTO` produces a warning,
  `%` in commands becomes `StandardInputData=`, `@reboot` becomes a monotonic
  timer.
- Golden-file tests and `systemd-analyze verify` of the generated units in CI.
- CI: rustfmt, clippy, tests on Linux/macOS/Windows, MSRV 1.80, gitleaks, and
  a cross-check of every translation against `systemd-analyze calendar`.
