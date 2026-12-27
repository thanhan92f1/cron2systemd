use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use cron2systemd::Schedule;

/// Convert crontab entries into systemd .service + .timer units.
#[derive(Parser)]
#[command(name = "cron2systemd", version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the OnCalendar= equivalent of one cron expression.
    Explain(ExplainArgs),
}

#[derive(Args)]
struct ExplainArgs {
    /// Cron expression: five fields or an @keyword. Quote it, or pass the
    /// fields as separate arguments.
    #[arg(required = true, num_args = 1..)]
    expression: Vec<String>,

    /// Print only the OnCalendar= values, one per line.
    #[arg(short, long)]
    quiet: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Explain(args) => run_explain(&args),
    };
    match result {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run_explain(args: &ExplainArgs) -> Result<ExitCode, String> {
    let joined = args.expression.join(" ");
    let expression = joined.trim();
    if expression.eq_ignore_ascii_case("@reboot") {
        if args.quiet {
            return Err("@reboot has no OnCalendar= equivalent".to_string());
        }
        println!("cron:    @reboot");
        println!("systemd: OnBootSec=1min (system units) or OnStartupSec=1min (user units)");
        println!("note: @reboot is not a calendar event; use a monotonic timer instead.");
        return Ok(ExitCode::SUCCESS);
    }

    let schedule = Schedule::parse(expression)
        .map_err(|e| format!("invalid cron expression `{expression}`: {e}"))?;
    let calendars = schedule.on_calendar();
    if schedule.never_matches() {
        eprintln!("warning: `{expression}` can never fire (the day does not exist in the selected months)");
    }
    if args.quiet {
        for calendar in &calendars {
            println!("{calendar}");
        }
        return Ok(ExitCode::SUCCESS);
    }

    println!("cron: {expression}");
    for calendar in &calendars {
        println!("OnCalendar={calendar}");
    }
    if schedule.uses_or_semantics() {
        println!(
            "note: both day-of-month and day-of-week are restricted, so cron runs the job when EITHER \
             matches; systemd ANDs the fields of one expression, so one OnCalendar= line per day field is needed."
        );
    }
    if expression.eq_ignore_ascii_case("@weekly") {
        println!(
            "note: cron's @weekly runs on Sunday, while systemd's `weekly` shorthand means Monday."
        );
    }
    for calendar in &calendars {
        println!("check: systemd-analyze calendar '{calendar}'");
    }
    Ok(ExitCode::SUCCESS)
}
