use clap::{ArgAction, Parser};
use lnxmaster::apply::{Mode, apply};
use lnxmaster::prefs::GSettings;
use lnxmaster::report;
use lnxmaster::settings::SETTINGS;
use std::process::ExitCode;

/// Säätää tämän Linux-työpöydän valmiiksi lnxmasterin sisäänrakennetuilla asetuksilla.
///
/// Ilman argumentteja kaikki asetukset otetaan käyttöön nykyiselle
/// käyttäjälle. Ajon voi toistaa turvallisesti. Mitään ei tarvitse konfiguroida.
#[derive(Parser)]
#[command(
    version,
    override_usage = "lnxmaster [VALINNAT]",
    disable_help_flag = true,
    disable_version_flag = true,
    help_template = "{about-with-newline}\nKäyttö: {usage}\n\nValinnat:\n{options}"
)]
struct Cli {
    /// Näytä mitä muuttuisi, kirjoittamatta mitään.
    #[arg(short = 'n', long)]
    dry_run: bool,

    /// Näytä tämä ohje.
    #[arg(short, long, action = ArgAction::Help)]
    help: Option<bool>,

    /// Näytä versio.
    #[arg(short = 'V', long, action = ArgAction::Version)]
    version: Option<bool>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mode = if cli.dry_run {
        Mode::DryRun
    } else {
        Mode::Apply
    };
    let mut prefs = GSettings::new();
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
