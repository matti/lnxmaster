//! Opt-in desktop service. The user's keyring is available after graphical login.
use crate::user_units::{control, install};
use std::io;

const OWNED: &str = "# Managed by lnxmaster --kia\n";
const NAME: &str = "kiad.service";
const UNIT: &str = "[Unit]
Description=Kia Connect service and parking history
PartOf=graphical-session.target
ConditionFileIsExecutable=%h/.local/bin/kiad

[Service]
Type=exec
UMask=0077
ExecStart=%h/.local/bin/kiad serve
Restart=on-failure
RestartSec=30
TimeoutStopSec=30
LimitCORE=0

[Install]
WantedBy=graphical-session.target
";

pub fn run(dry: bool) -> io::Result<()> {
    let home = std::env::home_dir().ok_or_else(|| io::Error::other("Missing home"))?;
    if !dry && !home.join(".local/bin/kiad").is_file() {
        return Err(io::Error::other("Install kiad first"));
    }
    let dir = home.join(".config/systemd/user");
    let files = [(NAME.to_string(), format!("{OWNED}{UNIT}"))];
    let changed = install(&dir, OWNED, &files, dry)?;
    if dry {
        return Ok(());
    }
    control(&["daemon-reload"])?;
    control(&["enable", NAME])?;
    control(&[if changed { "restart" } else { "start" }, NAME])?;
    control(&["is-enabled", "--quiet", NAME])?;
    control(&["is-active", "--quiet", NAME])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kia_stays_scoped_to_the_graphical_session() {
        assert!(UNIT.contains("PartOf=graphical-session.target"));
        assert!(UNIT.contains("WantedBy=graphical-session.target"));
        assert!(UNIT.contains("ExecStart=%h/.local/bin/kiad serve"));
        assert!(!UNIT.contains("Environment="));
        assert_ne!(OWNED, "# Managed by lnxmaster --adhd\n");
    }
}
