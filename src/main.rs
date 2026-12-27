use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use cron2systemd::{convert, parse, Flavor, Options, Schedule, UnitFile};

/// Exit status when --strict is given and warnings were emitted.
const EXIT_WARNINGS: u8 = 3;

/// Convert crontab entries into systemd .service + .timer units.
#[derive(Parser)]
#[command(name = "cron2systemd", version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Convert a crontab into systemd .service + .timer unit files.
    Convert(ConvertArgs),
    /// Print the OnCalendar= equivalent of one cron expression.
    Explain(ExplainArgs),
}

#[derive(Args)]
struct ConvertArgs {
    /// Crontab to read; omit or use `-` for standard input.
    file: Option<PathBuf>,

    /// Parse the system format with a user column (/etc/crontab, /etc/cron.d/*).
    /// This is the default for files under /etc/crontab and /etc/cron.d/.
    #[arg(long, conflicts_with = "user")]
    system: bool,

    /// Parse the per-user format without a user column (crontab -e).
    #[arg(long)]
    user: bool,

    /// Write the unit files into this directory instead of printing them.
    #[arg(short, long, value_name = "DIR")]
    output_dir: Option<PathBuf>,

    /// Print the units even if --output-dir is given; write nothing.
    #[arg(short = 'n', long)]
    dry_run: bool,

    /// Overwrite existing files in --output-dir.
    #[arg(long)]
    force: bool,

    /// Prefix for unit names (<prefix>-<NN>-<program>).
    #[arg(long, value_name = "NAME", default_value = "cron")]
    prefix: String,

    /// Add Persistent=true: run missed jobs after downtime (like anacron).
    #[arg(long)]
    persistent: bool,

    /// Add RandomizedDelaySec= with this time span (e.g. 5min).
    #[arg(long, value_name = "SPAN")]
    randomized_delay: Option<String>,

    /// Add AccuracySec= with this time span (systemd's default is 1min).
    #[arg(long, value_name = "SPAN")]
    accuracy: Option<String>,

    /// Add WorkingDirectory= to every service.
    #[arg(long, value_name = "DIR")]
    working_dir: Option<String>,

    /// Delay for @reboot jobs (OnBootSec= / OnStartupSec=).
    #[arg(long, value_name = "SPAN", default_value = "1min")]
    reboot_delay: String,

    /// Treat warnings as errors: write nothing and exit with status 3.
    #[arg(long)]
    strict: bool,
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
        Command::Convert(args) => run_convert(&args),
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

fn run_convert(args: &ConvertArgs) -> Result<ExitCode, String> {
    validate_prefix(&args.prefix)?;
    let settings = [
        ("--randomized-delay", args.randomized_delay.as_deref()),
        ("--accuracy", args.accuracy.as_deref()),
        ("--working-dir", args.working_dir.as_deref()),
        ("--reboot-delay", Some(args.reboot_delay.as_str())),
    ];
    for (flag, value) in settings {
        if let Some(value) = value {
            validate_setting(flag, value)?;
        }
    }

    let input = args.file.as_deref().filter(|path| *path != Path::new("-"));
    let (source, source_name) = match input {
        Some(path) => (
            fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?,
            path.display().to_string(),
        ),
        None => {
            let mut text = String::new();
            io::stdin()
                .read_to_string(&mut text)
                .map_err(|e| format!("cannot read standard input: {e}"))?;
            (text, "stdin".to_string())
        }
    };
    let flavor = if args.system {
        Flavor::System
    } else if args.user {
        Flavor::User
    } else {
        infer_flavor(input)
    };

    let crontab = match parse(&source, flavor) {
        Ok(crontab) => crontab,
        Err(errors) => {
            for error in &errors {
                eprintln!("error: {source_name}: {error}");
            }
            return Ok(ExitCode::FAILURE);
        }
    };
    let options = Options {
        prefix: args.prefix.clone(),
        source_name: source_name.clone(),
        persistent: args.persistent,
        randomized_delay: args.randomized_delay.clone(),
        accuracy: args.accuracy.clone(),
        working_directory: args.working_dir.clone(),
        reboot_delay: args.reboot_delay.clone(),
    };
    let conversion = convert(&crontab, &options);
    for warning in &conversion.warnings {
        eprintln!(
            "warning: {source_name}: line {}: {}",
            warning.line, warning.message
        );
    }
    if args.strict && !conversion.warnings.is_empty() {
        eprintln!("error: warnings are treated as errors (--strict)");
        return Ok(ExitCode::from(EXIT_WARNINGS));
    }
    if conversion.units.is_empty() {
        eprintln!("note: {source_name} contains no cron jobs");
    }

    match &args.output_dir {
        Some(dir) if !args.dry_run => write_units(dir, &conversion.units, args.force, flavor)?,
        _ => print_units(&conversion.units).map_err(|e| format!("cannot write output: {e}"))?,
    }

    Ok(ExitCode::SUCCESS)
}

/// System crontabs live in /etc/crontab and /etc/cron.d/; everything else is
/// assumed to be a per-user crontab.
fn infer_flavor(path: Option<&Path>) -> Flavor {
    match path {
        Some(path) if path.starts_with("/etc/crontab") || path.starts_with("/etc/cron.d") => {
            Flavor::System
        }
        _ => Flavor::User,
    }
}

fn validate_prefix(prefix: &str) -> Result<(), String> {
    let valid = !prefix.is_empty()
        && prefix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'));
    if valid {
        Ok(())
    } else {
        Err(format!(
            "invalid --prefix `{prefix}`: use only ASCII letters, digits, `-`, `_`, `.` and `:`"
        ))
    }
}

fn validate_setting(flag: &str, value: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        Err(format!("invalid {flag} value `{}`", value.escape_debug()))
    } else {
        Ok(())
    }
}

fn print_units(units: &[UnitFile]) -> io::Result<()> {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for (index, unit) in units.iter().enumerate() {
        if index > 0 {
            writeln!(out)?;
        }
        writeln!(out, "### {}", unit.name)?;
        out.write_all(unit.contents.as_bytes())?;
    }
    out.flush()
}

fn write_units(dir: &Path, units: &[UnitFile], force: bool, flavor: Flavor) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    if !force {
        if let Some(existing) = units.iter().map(|u| dir.join(&u.name)).find(|p| p.exists()) {
            return Err(format!(
                "{} already exists (use --force to overwrite)",
                existing.display()
            ));
        }
    }
    for unit in units {
        let path = dir.join(&unit.name);
        fs::write(&path, &unit.contents)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    eprintln!("wrote {} unit files to {}", units.len(), dir.display());
    let timers: Vec<&str> = units
        .iter()
        .map(|u| u.name.as_str())
        .filter(|name| name.ends_with(".timer"))
        .collect();
    if !timers.is_empty() {
        let (target, systemctl) = match flavor {
            Flavor::System => ("/etc/systemd/system/", "systemctl"),
            Flavor::User => ("~/.config/systemd/user/", "systemctl --user"),
        };
        eprintln!("next: copy them to {target}, then run:");
        eprintln!("  {systemctl} daemon-reload");
        eprintln!("  {systemctl} enable --now {}", timers.join(" "));
    }
    Ok(())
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
