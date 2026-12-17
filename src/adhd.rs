//! Explicit opt-in for the user's ADHD installation. No desktop settings are applied.
use crate::user_units::{control, install};
use std::{fs, io};

const OWNED: &str = "# Managed by lnxmaster --adhd\n";
const JOBS: &[(&str, &str, &str)] = &[
    ("adhd-telegram", "adhd telegram", ""),
    ("adhd-aamu", "adhd aamu", "*-*-* 07:00:00"),
    ("adhd-paiva", "adhd paiva", "*-*-* 09,12,15,18:00:00"),
    ("adhd-yo", "adhd yo", "*-*-* 00:15:00"),
    ("adhd-posti", "adhd posti", "*-*-* *:00/5:00"),
    (
        "kia-huolto-tarkista",
        "kia-huolto --kansio %h/dev/kia-huoltovaraus tarkista",
        "Mon *-*-* 08:00:00",
    ),
    (
        "kia-huolto-muistuta",
        "kia-huolto --kansio %h/dev/kia-huoltovaraus muistuta",
        "*-*-* 00/2:00:00",
    ),
];

fn units(kia: bool) -> Vec<(String, String)> {
    let mut files = vec![(
        "adhd.slice".into(),
        format!(
            "{OWNED}[Unit]\nDescription=ADHD background workload\n[Slice]\nMemoryHigh=3G\nMemoryMax=4G\nMemorySwapMax=512M\nCPUQuota=100%\nCPUWeight=25\nIOWeight=10\nTasksMax=512\n"
        ),
    )];
    for &(name, cmd, calendar) in JOBS {
        if !kia && name.starts_with("kia-") {
            continue;
        }
        let mut service=format!("{OWNED}[Unit]
Description={name}
ConditionPathExists=%h/.config/adhd/linux-active
[Service]
Type=exec
Slice=adhd.slice
WorkingDirectory=%h
UMask=0077
Environment=PATH=%h/.local/bin:%h/bin:%h/.local/share/mise/installs/node/22/bin:/usr/local/bin:/usr/bin:/bin
Environment=TZ=Europe/Helsinki TOKIO_WORKER_THREADS=2
Environment=ADHD_HOME=%h/dev/adhd
Environment=ADHD_CLAUDE_BIN=%h/.local/bin/claude
UnsetEnvironment=CODEX_THREAD_ID CODEX_SESSION_ID CLAUDECODE
ExecStart=%h/.local/bin/{cmd}
TimeoutStopSec=90s
Nice=15
CPUSchedulingPolicy=batch
IOSchedulingClass=idle
StandardOutput=append:%h/.local/state/adhd/logs/{name}.log
StandardError=inherit
");
        if calendar.is_empty() {
            service
                .push_str("Restart=always\nRestartSec=12s\n[Install]\nWantedBy=default.target\n");
        } else {
            // Scheduled commands can detach workers that must finish after their parent exits.
            service.push_str("ExitType=cgroup\n");
            files.push((
                format!("{name}.timer"),
                format!(
                    "{OWNED}[Unit]
Description=Schedule {name}
[Timer]
OnCalendar={calendar} Europe/Helsinki
AccuracySec=5s
Persistent=false
[Install]
WantedBy=timers.target
"
                ),
            ));
        }
        files.push((format!("{name}.service"), service));
    }
    files
}

pub fn run(dry: bool) -> io::Result<()> {
    let home = std::env::home_dir().ok_or_else(|| io::Error::other("Missing home"))?;
    let kia = home.join(".local/bin/kia-huolto").is_file()
        && home.join("dev/kia-huoltovaraus/kia-huolto.toml").is_file();
    if !dry {
        for p in [
            ".local/bin/adhd",
            ".config/adhd/config.toml",
            ".config/adhd/telegram-token",
            ".config/adhd/linux-active",
            ".local/state/adhd/telegram-offset",
            "dev/adhd/Cargo.toml",
        ] {
            if !home.join(p).is_file() {
                return Err(io::Error::other(format!("Missing {p}")));
            }
        }
        fs::create_dir_all(home.join(".local/state/adhd/logs"))?;
    }
    let files = units(kia);
    let dir = home.join(".config/systemd/user");
    let changed = install(&dir, OWNED, &files, dry)?;
    if dry {
        return Ok(());
    }
    control(&["daemon-reload"])?;
    for (name, _) in files {
        if name.ends_with(".timer") || name == "adhd-telegram.service" {
            control(&["enable", "--now", &name])?;
            if changed && name.ends_with(".timer") {
                control(&["restart", &name])?
            }
            control(&["is-enabled", "--quiet", &name])?;
            control(&["is-active", "--quiet", &name])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timers_have_services_and_no_automatic_replay() {
        let all = units(true);
        assert_eq!(all.len(), 14);
        assert_eq!(units(false).len(), 10);
        let slice = all
            .iter()
            .find(|(n, _)| n == "adhd.slice")
            .unwrap()
            .1
            .as_str();
        assert!(slice.contains("CPUQuota=100%"));
        assert!(slice.contains("IOWeight=10"));
        for (name, body) in &all {
            if let Some(prefix) = name.strip_suffix(".timer") {
                assert!(all.iter().any(|(n, _)| n == &format!("{prefix}.service")));
                assert!(body.contains("Persistent=false"));
                assert!(body.contains("Europe/Helsinki"));
            } else if name.ends_with(".service") {
                assert!(body.contains("ConditionPathExists=%h/.config/adhd/linux-active"));
                assert!(body.contains("ADHD_CLAUDE_BIN=%h/.local/bin/claude"));
                assert!(body.contains("Nice=15"));
                assert!(body.contains("CPUSchedulingPolicy=batch"));
                assert!(body.contains("IOSchedulingClass=idle"));
                assert_eq!(
                    body.contains("ExitType=cgroup"),
                    name != "adhd-telegram.service"
                );
            }
        }
    }
    #[test]
    fn scoped_install_is_repeatable_and_preserves_foreign_units() {
        let d = std::env::temp_dir().join(format!("lnxmaster-adhd-{}", std::process::id()));
        let files = units(true);
        assert!(install(&d, OWNED, &files, true).unwrap());
        assert!(!d.exists());
        fs::create_dir(&d).unwrap();
        let other = d.join("adhd-telegram.service");
        fs::write(&other, "mine").unwrap();
        assert!(install(&d, OWNED, &files, false).is_err());
        assert_eq!(fs::read_to_string(&other).unwrap(), "mine");
        assert!(!d.join("adhd.slice").exists());
        fs::remove_file(other).unwrap();
        assert!(install(&d, OWNED, &files, false).unwrap());
        assert!(!install(&d, OWNED, &files, false).unwrap());
        fs::remove_dir_all(d).unwrap();
    }
}
