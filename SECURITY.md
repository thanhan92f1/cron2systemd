# Security policy

## Supported versions

Only the latest released version receives fixes.

## Reporting a vulnerability

Please do **not** open a public issue for security problems.
Report them privately through GitHub's
[private vulnerability reporting](https://github.com/thanhan92f1/cron2systemd/security/advisories/new)
("Security" tab, "Report a vulnerability").

You can expect an initial answer within a week. Please include the crontab
input (redacted as needed), the command line, and the generated output.

cron2systemd writes unit files that are later run by systemd, often as root.
Problems where crafted crontab input produces units that execute something
other than the original command (for example through quoting or `%`
specifier handling) are considered security issues.
