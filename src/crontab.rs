//! Parsing of crontab files in the per-user and the system format.

use std::error::Error;
use std::fmt;

use crate::schedule::Schedule;

/// The crontab dialect to parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    /// A per-user crontab (`crontab -e`): five time fields, then the command.
    User,
    /// A system crontab (`/etc/crontab`, `/etc/cron.d/*`): five time fields,
    /// a user name, then the command.
    System,
}

/// When a crontab entry runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Timing {
    /// `@reboot`: once when cron starts.
    Reboot,
    /// A calendar schedule (five fields or a keyword such as `@daily`).
    Calendar(Schedule),
}

/// One job line of a crontab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// 1-based line number in the source.
    pub line: usize,
    /// The schedule as written: five fields joined by single spaces, or the keyword.
    pub schedule_text: String,
    /// When the job runs.
    pub timing: Timing,
    /// The user column of system crontabs.
    pub user: Option<String>,
    /// The shell command, with `\%` unescaped and anything after the first
    /// unescaped `%` removed.
    pub command: String,
    /// Text that cron would feed to the command on standard input: everything
    /// after the first unescaped `%`, with further `%` turned into newlines.
    pub stdin: Option<String>,
    /// Environment assignments in effect for this entry, in definition order.
    pub env: Vec<(String, String)>,
    /// Comment lines directly above the entry (without the leading `#`).
    pub comments: Vec<String>,
    /// The original line, trimmed.
    pub raw: String,
}

impl Entry {
    /// Returns the value of an environment variable in effect for this entry.
    pub fn env_var(&self, name: &str) -> Option<&str> {
        self.env
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// A parsed crontab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crontab {
    /// The dialect the crontab was parsed as.
    pub flavor: Flavor,
    /// Job entries in source order.
    pub entries: Vec<Entry>,
}

/// A problem with one line of a crontab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// 1-based line number.
    pub line: usize,
    /// Human-readable description.
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl Error for ParseError {}

/// Parses a crontab.
///
/// Blank lines and `#` comments are skipped, `NAME=value` lines set
/// environment variables for the entries that follow them, and every other
/// line must be a job entry.
///
/// # Errors
///
/// Returns every invalid line, so that all problems can be reported at once.
///
/// ```
/// use cron2systemd::{parse, Flavor};
///
/// let crontab = parse("MAILTO=\"\"\n*/5 * * * * root /usr/bin/check\n", Flavor::System).unwrap();
/// let entry = &crontab.entries[0];
/// assert_eq!(entry.user.as_deref(), Some("root"));
/// assert_eq!(entry.command, "/usr/bin/check");
/// assert_eq!(entry.env_var("MAILTO"), Some(""));
/// ```
pub fn parse(source: &str, flavor: Flavor) -> Result<Crontab, Vec<ParseError>> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    let mut env: Vec<(String, String)> = Vec::new();
    let mut comments: Vec<String> = Vec::new();

    for (index, raw_line) in source.lines().enumerate() {
        let line_number = index + 1;
        let line = raw_line.trim();
        if line.is_empty() {
            comments.clear();
            continue;
        }
        if let Some(text) = line.strip_prefix('#') {
            let text = text.trim();
            // Commented-out jobs are not descriptions of the next job.
            let is_disabled_job = starts_entry(text) && parse_entry(text, flavor).is_ok();
            if !text.is_empty() && !is_disabled_job {
                comments.push(text.to_string());
            }
            continue;
        }
        let pending_comments = std::mem::take(&mut comments);
        if starts_entry(line) {
            match parse_entry(line, flavor) {
                Ok(parsed) => entries.push(Entry {
                    line: line_number,
                    schedule_text: parsed.schedule_text,
                    timing: parsed.timing,
                    user: parsed.user,
                    command: parsed.command,
                    stdin: parsed.stdin,
                    env: env.clone(),
                    comments: pending_comments,
                    raw: line.to_string(),
                }),
                Err(message) => errors.push(ParseError {
                    line: line_number,
                    message,
                }),
            }
        } else if let Some((name, value)) = parse_env(line) {
            match env.iter_mut().find(|(key, _)| *key == name) {
                Some(slot) => slot.1 = value,
                None => env.push((name, value)),
            }
        } else {
            errors.push(ParseError {
                line: line_number,
                message:
                    "expected a cron entry, an environment assignment (NAME=value) or a comment"
                        .to_string(),
            });
        }
    }

    if errors.is_empty() {
        Ok(Crontab { flavor, entries })
    } else {
        Err(errors)
    }
}

/// The minute field of a job starts with a digit or `*`; keywords start with `@`.
fn starts_entry(line: &str) -> bool {
    matches!(line.chars().next(), Some(c) if c.is_ascii_digit() || c == '*' || c == '@')
}

struct ParsedEntry {
    schedule_text: String,
    timing: Timing,
    user: Option<String>,
    command: String,
    stdin: Option<String>,
}

fn parse_entry(line: &str, flavor: Flavor) -> Result<ParsedEntry, String> {
    let missing_command = || "missing command".to_string();
    let (schedule_text, rest) = if line.starts_with('@') {
        let (keyword, rest) = split_token(line).ok_or_else(missing_command)?;
        (keyword.to_string(), rest)
    } else {
        let mut rest = line;
        let mut fields = Vec::with_capacity(5);
        for _ in 0..5 {
            let (field, remainder) = split_token(rest)
                .ok_or_else(|| "expected five time fields followed by a command".to_string())?;
            fields.push(field);
            rest = remainder;
        }
        (fields.join(" "), rest)
    };

    let timing = if schedule_text.eq_ignore_ascii_case("@reboot") {
        Timing::Reboot
    } else {
        Timing::Calendar(Schedule::parse(&schedule_text).map_err(|e| e.to_string())?)
    };

    let (user, rest) = match flavor {
        Flavor::User => (None, rest),
        Flavor::System => {
            let (user, rest) = split_token(rest)
                .ok_or_else(|| "missing user field (system crontab format)".to_string())?;
            if user.contains('/') || user.contains('=') {
                return Err(format!(
                    "`{user}` is not a valid user name; is this a per-user crontab (no user column)?"
                ));
            }
            (Some(user.to_string()), rest)
        }
    };

    let (command, stdin) = split_percent(rest);
    if command.trim().is_empty() {
        return Err(missing_command());
    }
    Ok(ParsedEntry {
        schedule_text,
        timing,
        user,
        command,
        stdin,
    })
}

/// Splits off the first whitespace-delimited token and returns it with the
/// rest of the text (leading whitespace removed).
fn split_token(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if text.is_empty() {
        return None;
    }
    Some(match text.find(char::is_whitespace) {
        Some(end) => (&text[..end], text[end..].trim_start()),
        None => (text, ""),
    })
}

/// Applies cron's `%` rules: the first unescaped `%` ends the command and
/// starts standard input; later unescaped `%` become newlines; `\%` is a
/// literal `%`.
fn split_percent(text: &str) -> (String, Option<String>) {
    let mut command = String::new();
    let mut input: Option<String> = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let literal = if c == '\\' && chars.peek() == Some(&'%') {
            chars.next();
            '%'
        } else if c == '%' {
            match input.as_mut() {
                Some(buffer) => buffer.push('\n'),
                None => input = Some(String::new()),
            }
            continue;
        } else {
            c
        };
        match input.as_mut() {
            Some(buffer) => buffer.push(literal),
            None => command.push(literal),
        }
    }
    (command.trim_end().to_string(), input)
}

/// Parses `NAME=value`, `NAME = value`, `NAME="quoted value"`.
fn parse_env(line: &str) -> Option<(String, String)> {
    let (name, value) = line.split_once('=')?;
    let name = name.trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    let value = value.trim();
    let bytes = value.as_bytes();
    let value = if bytes.len() >= 2
        && (bytes[0] == b'"' || bytes[0] == b'\'')
        && bytes[bytes.len() - 1] == bytes[0]
    {
        &value[1..value.len() - 1]
    } else {
        value
    };
    Some((name.to_string(), value.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_ok(source: &str, flavor: Flavor) -> Crontab {
        parse(source, flavor).unwrap_or_else(|errors| panic!("unexpected errors: {errors:?}"))
    }

    #[test]
    fn parses_user_crontab() {
        let crontab = parse_ok(
            "# nightly backup\n\
             30 2 * * * /usr/local/bin/backup --full\n\
             \n\
             @hourly   echo hi\n\
             @reboot /opt/app/start\n",
            Flavor::User,
        );
        assert_eq!(crontab.flavor, Flavor::User);
        assert_eq!(crontab.entries.len(), 3);

        let backup = &crontab.entries[0];
        assert_eq!(backup.line, 2);
        assert_eq!(backup.schedule_text, "30 2 * * *");
        assert_eq!(backup.command, "/usr/local/bin/backup --full");
        assert_eq!(backup.user, None);
        assert_eq!(backup.comments, vec!["nightly backup"]);
        assert_eq!(backup.raw, "30 2 * * * /usr/local/bin/backup --full");
        assert!(matches!(backup.timing, Timing::Calendar(_)));

        let hourly = &crontab.entries[1];
        assert_eq!(hourly.schedule_text, "@hourly");
        assert_eq!(hourly.command, "echo hi");
        assert!(hourly.comments.is_empty(), "blank line resets comments");

        assert_eq!(crontab.entries[2].timing, Timing::Reboot);
    }

    #[test]
    fn parses_system_crontab_user_column() {
        let crontab = parse_ok(
            "17 *\t* * *\troot    cd / && run-parts --report /etc/cron.hourly\n\
             0 4 * * 0 www-data /usr/bin/php /srv/app/cron.php\n",
            Flavor::System,
        );
        assert_eq!(crontab.entries[0].user.as_deref(), Some("root"));
        assert_eq!(
            crontab.entries[0].command,
            "cd / && run-parts --report /etc/cron.hourly"
        );
        assert_eq!(crontab.entries[0].schedule_text, "17 * * * *");
        assert_eq!(crontab.entries[1].user.as_deref(), Some("www-data"));
    }

    #[test]
    fn environment_applies_to_following_entries() {
        let crontab = parse_ok(
            "* * * * * first\n\
             SHELL=/bin/bash\n\
             PATH = /usr/local/bin:/usr/bin\n\
             MAILTO=\"ops@example.com\"\n\
             * * * * * second\n\
             SHELL='/bin/zsh'\n\
             EMPTY=\n\
             * * * * * third\n",
            Flavor::User,
        );
        assert!(crontab.entries[0].env.is_empty());
        assert_eq!(
            crontab.entries[1].env,
            vec![
                ("SHELL".to_string(), "/bin/bash".to_string()),
                ("PATH".to_string(), "/usr/local/bin:/usr/bin".to_string()),
                ("MAILTO".to_string(), "ops@example.com".to_string()),
            ]
        );
        let third = &crontab.entries[2];
        assert_eq!(
            third.env_var("SHELL"),
            Some("/bin/zsh"),
            "redefinition replaces"
        );
        assert_eq!(third.env.len(), 4, "order of first definition is kept");
        assert_eq!(third.env_var("EMPTY"), Some(""));
        assert_eq!(third.env_var("MISSING"), None);
    }

    #[test]
    fn environment_quotes_must_match() {
        assert_eq!(
            parse_env("A=\"x'"),
            Some(("A".to_string(), "\"x'".to_string()))
        );
        assert_eq!(parse_env("A=\"\""), Some(("A".to_string(), String::new())));
        assert_eq!(parse_env("A=\""), Some(("A".to_string(), "\"".to_string())));
        assert_eq!(
            parse_env("A = b=c"),
            Some(("A".to_string(), "b=c".to_string()))
        );
        assert_eq!(parse_env("=x"), None);
        assert_eq!(parse_env("A B=x"), None);
        assert_eq!(parse_env("no assignment"), None);
    }

    #[test]
    fn percent_signs_follow_cron_rules() {
        assert_eq!(split_percent("date +\\%F"), ("date +%F".to_string(), None));
        assert_eq!(
            split_percent("mail -s hi root%line one%line two"),
            (
                "mail -s hi root".to_string(),
                Some("line one\nline two".to_string())
            )
        );
        assert_eq!(
            split_percent("cat%100\\% done%"),
            ("cat".to_string(), Some("100% done\n".to_string()))
        );
        assert_eq!(split_percent("echo \\n"), ("echo \\n".to_string(), None));
        assert_eq!(split_percent("trailing   "), ("trailing".to_string(), None));
    }

    #[test]
    fn commented_out_jobs_are_not_descriptions() {
        let crontab = parse_ok(
            "# Rotate logs\n# 0 3 * * * /usr/bin/old-job\n0 4 * * * /usr/bin/new-job\n",
            Flavor::User,
        );
        assert_eq!(crontab.entries[0].comments, vec!["Rotate logs"]);
    }

    #[test]
    fn handles_crlf_and_bom() {
        let crontab = parse_ok("\u{feff}A=1\r\n0 1 * * * job\r\n", Flavor::User);
        assert_eq!(crontab.entries[0].command, "job");
        assert_eq!(crontab.entries[0].env_var("A"), Some("1"));
    }

    #[test]
    fn reports_all_errors_with_line_numbers() {
        let errors = parse(
            "0 0 * * *\n\
             61 * * * * job\n\
             ok * * * job\n\
             * * * * * job\n\
             @fortnightly job\n\
             @daily\n\
             * * *\n",
            Flavor::User,
        )
        .unwrap_err();
        let lines: Vec<usize> = errors.iter().map(|e| e.line).collect();
        assert_eq!(lines, vec![1, 2, 3, 5, 6, 7]);
        assert_eq!(errors[0].message, "missing command");
        assert!(errors[1].message.contains("out of range"));
        assert!(errors[2].message.contains("environment assignment"));
        assert!(errors[3].message.contains("@fortnightly"));
        assert_eq!(errors[4].message, "missing command");
        assert!(errors[5].message.contains("five time fields"));
        assert_eq!(
            errors[1].to_string(),
            format!("line 2: {}", errors[1].message)
        );
    }

    #[test]
    fn system_format_rejects_missing_or_suspicious_user() {
        let errors = parse(
            "0 0 * * * /usr/bin/job --flag\n0 0 * * *  root\n0 0 * * *\n",
            Flavor::System,
        )
        .unwrap_err();
        assert_eq!(errors.len(), 3);
        assert!(errors[0].message.contains("per-user crontab"));
        assert_eq!(errors[1].message, "missing command");
        assert!(errors[2].message.contains("missing user field"));
    }

    #[test]
    fn only_percent_is_not_a_command() {
        let errors = parse("* * * * * %just input\n", Flavor::User).unwrap_err();
        assert_eq!(errors[0].message, "missing command");
    }
}
