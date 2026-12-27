//! Command-line tests for `cron2systemd explain`.

use std::process::{Command, Output};

fn explain(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cron2systemd"))
        .arg("explain")
        .args(args)
        .output()
        .expect("failed to run cron2systemd")
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8")
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("stderr is UTF-8")
}

#[test]
fn explains_a_simple_expression() {
    let output = explain(&["30 2 * * 1-5"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "cron: 30 2 * * 1-5\n\
         OnCalendar=Mon..Fri *-*-* 02:30:00\n\
         check: systemd-analyze calendar 'Mon..Fri *-*-* 02:30:00'\n"
    );
}

#[test]
fn accepts_fields_as_separate_arguments() {
    let output = explain(&["0", "5", "*", "*", "*"]);
    assert!(output.status.success());
    assert!(stdout(&output).contains("OnCalendar=*-*-* 05:00:00\n"));
}

#[test]
fn quiet_prints_one_line_per_calendar() {
    let output = explain(&["-q", "0 0 1-7 * mon"]);
    assert!(output.status.success());
    assert_eq!(stdout(&output), "*-*-01..07 00:00:00\nMon *-*-* 00:00:00\n");
}

#[test]
fn explains_or_semantics() {
    let output = explain(&["0 0 1 * 1"]);
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("OnCalendar=*-*-01 00:00:00\nOnCalendar=Mon *-*-* 00:00:00\n"));
    assert!(text.contains("EITHER"));
}

#[test]
fn warns_about_weekly_keyword_difference() {
    let output = explain(&["@weekly"]);
    assert!(output.status.success());
    let text = stdout(&output);
    assert!(text.contains("OnCalendar=Sun *-*-* 00:00:00\n"));
    assert!(text.contains("Monday"));
}

#[test]
fn reboot_is_explained_but_has_no_calendar() {
    let output = explain(&["@reboot"]);
    assert!(output.status.success());
    assert!(stdout(&output).contains("OnBootSec="));

    let quiet = explain(&["--quiet", "@reboot"]);
    assert_eq!(quiet.status.code(), Some(1));
    assert!(stderr(&quiet).contains("no OnCalendar= equivalent"));
}

#[test]
fn warns_when_schedule_never_fires() {
    let output = explain(&["-q", "0 0 30 2 *"]);
    assert!(output.status.success());
    assert_eq!(stdout(&output), "*-02-30 00:00:00\n");
    assert!(stderr(&output).contains("can never fire"));
}

#[test]
fn invalid_expression_fails() {
    let output = explain(&["61 * * * *"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).is_empty());
    let text = stderr(&output);
    assert!(
        text.contains("invalid cron expression `61 * * * *`"),
        "{text}"
    );
    assert!(text.contains("out of range 0-59"), "{text}");
}

#[test]
fn missing_expression_is_a_usage_error() {
    let output = explain(&[]);
    assert_eq!(output.status.code(), Some(2));
}
