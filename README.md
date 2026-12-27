# cron2systemd

Convert crontab entries into systemd `.service` + `.timer` unit pairs.

> Status: early development. The first release (v0.1.0) is being prepared.

## Why

"How do I turn this crontab line into a systemd timer?" is a recurring
question, and translating cron fields into `OnCalendar=` by hand is easy to
get subtly wrong:

* cron's `@weekly` means Sunday, systemd's `weekly` shorthand means Monday;
* when *both* day-of-month and day-of-week are restricted, cron runs the job
  when **either** matches, while systemd requires **all** fields of one
  `OnCalendar=` expression to match (the classic "first Monday of the month"
  trap, `0 0 1-7 * 1`);
* `%` in a cron command means "newline / standard input", but in a unit file
  it starts a specifier; `$` is expanded by systemd in `ExecStart=`.

cron2systemd reads a crontab and generates unit files that keep cron's
semantics.

## License

Licensed under either of

* Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
* MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.
