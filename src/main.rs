mod adhd;
mod kia;
mod user_units;
use clap::{ArgAction, Parser};
use lnxmaster::apply::{Mode, apply};
use lnxmaster::prefs::SystemPrefs;
use lnxmaster::report;
use lnxmaster::settings::SETTINGS;
use std::process::ExitCode;

/// Configures this Linux desktop with lnxmaster's built-in settings.
///
/// With no arguments, every setting is applied (using sudo if a system-wide setting needs changing).
/// Safe to re-run (idempotent). Nothing to configure.
#[derive(Parser)]
#[command(
    version,
    override_usage = "lnxmaster [OPTIONS]",
    disable_help_flag = true,
    disable_version_flag = true,
    help_template = "{about-with-newline}\nUsage: {usage}\n\nOptions:\n{options}"
)]
struct Cli {
    /// Install and activate only the opted-in ADHD user services and schedules.
    #[arg(long)]
    adhd: bool,
    /// Install and start only the local Kia service for graphical sessions.
    #[arg(long, conflicts_with = "adhd")]
    kia: bool,
    /// Show what would change without writing anything.
    #[arg(short = 'n', long)]
    dry_run: bool,

    /// Show this help message.
    #[arg(short, long, action = ArgAction::Help)]
    help: Option<bool>,

    /// Show version.
    #[arg(short = 'V', long, action = ArgAction::Version)]
    version: Option<bool>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.adhd || cli.kia {
        let run = if cli.kia { kia::run } else { adhd::run };
        return match run(cli.dry_run) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let mode = if cli.dry_run {
        Mode::DryRun
    } else {
        Mode::Apply
    };
    let mut prefs = SystemPrefs::new();
    let outcome = apply(&mut prefs, SETTINGS, mode);

    for entry in &outcome.entries {
        println!("{}", report::line(entry));
    }
    println!();
    for line in report::summary(&outcome) {
        println!("{line}");
    }

    if outcome.has_failures() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
