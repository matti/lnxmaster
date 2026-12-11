use super::{Systemd, read_optional_file};
use crate::error::{Error, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MODULES_CONF_NAME: &str = "99-lnxmaster-cake.conf";
const MODULES_CONF: &str = "# Managed by lnxmaster\nifb\nsch_cake\nact_mirred\n";
const USER_UNIT: &str = "bestlinkd.service";

impl Systemd {
    pub(super) fn bestlinkd_source(&self) -> PathBuf {
        self.local_bin_dir.join("bestlinkd")
    }

    fn cake_modules_conf_path(&self) -> PathBuf {
        self.systemd_etc_dir
            .parent()
            .unwrap_or(&self.systemd_etc_dir)
            .join("modules-load.d")
            .join(MODULES_CONF_NAME)
    }

    fn bestlinkd_test_cap_marker(&self) -> PathBuf {
        self.local_bin_dir.join(".bestlinkd.cap_net_admin")
    }

    pub(super) fn bestlinkd_shaper_ready(&self) -> Result<bool> {
        let bin = self.bestlinkd_source();
        if !bin.is_file() {
            return Ok(false);
        }
        let conf_ok = read_optional_file(&self.cake_modules_conf_path())? == MODULES_CONF;
        if !conf_ok {
            return Ok(false);
        }
        if !self.allow_sudo {
            return Ok(self.bestlinkd_test_cap_marker().is_file());
        }
        Ok(binary_has_cap_net_admin(&bin))
    }

    pub(super) fn apply_bestlinkd_shaper(&self) -> Result<()> {
        let bin = self.bestlinkd_source();
        let conf_path = self.cake_modules_conf_path();
        let conf_dir = conf_path
            .parent()
            .ok_or_else(|| Error("invalid modules-load.d path".into()))?;

        if self.allow_sudo {
            let script = r#"set -eu
mkdir -p -- "$2"
tmp=$(mktemp "$2/.99-lnxmaster-cake.conf.XXXXXXXX")
trap 'rm -f -- "$tmp"' EXIT
cat > "$tmp"
chmod 0644 "$tmp"
mv -fT -- "$tmp" "$3"
if command -v restorecon >/dev/null; then
    restorecon -- "$3" || true
fi
modprobe ifb sch_cake act_mirred
setcap cap_net_admin=ep "$1""#;

            let mut child = Command::new("sudo")
                .args(["--", "sh", "-c", script, "_"])
                .arg(&bin)
                .arg(conf_dir)
                .arg(&conf_path)
                .stdin(Stdio::piped())
                .spawn()
                .map_err(|e| Error(format!("start bestlinkd-shaper setup: {e}")))?;

            let write = child
                .stdin
                .take()
                .expect("piped stdin")
                .write_all(MODULES_CONF.as_bytes());
            let status = child
                .wait()
                .map_err(|e| Error(format!("wait for bestlinkd-shaper setup: {e}")))?;
            if !status.success() {
                return Err(Error(format!(
                    "bestlinkd-shaper setup exited with {status}"
                )));
            }
            write.map_err(|e| Error(format!("write modules-load.d conf: {e}")))?;
        } else {
            std::fs::create_dir_all(conf_dir)
                .map_err(|e| Error(format!("create modules-load.d dir: {e}")))?;
            std::fs::write(&conf_path, MODULES_CONF)
                .map_err(|e| Error(format!("write modules-load.d conf: {e}")))?;
            std::fs::write(self.bestlinkd_test_cap_marker(), "cap_net_admin=ep\n")
                .map_err(|e| Error(format!("write test cap marker: {e}")))?;
        }

        // Restart the user daemon (never via sudo) so it immediately inherits CAP_NET_ADMIN.
        let _ = Command::new(&self.systemctl_bin)
            .args(["--user", "try-restart", USER_UNIT])
            .status();

        Ok(())
    }
}

fn binary_has_cap_net_admin(path: &Path) -> bool {
    let Ok(out) = Command::new("getcap").arg(path).output() else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.contains("cap_net_admin=ep") || text.contains("cap_net_admin=eip")
}
