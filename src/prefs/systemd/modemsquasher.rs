use super::{Systemd, files_equal, read_optional_file};
use crate::error::{Error, Result};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const UNIT: &str = "modemsquasher.service";
const TEMPLATE: &str = include_str!("modemsquasher.service");

impl Systemd {
    pub(super) fn modemsquasher_source(&self) -> PathBuf {
        self.local_bin_dir.join("modemsquasher")
    }

    fn modemsquasher_unit_contents(&self) -> Result<String> {
        if self.user.is_empty()
            || self.user.len() > 64
            || self.user.starts_with('-')
            || !self
                .user
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err(Error(format!(
                "invalid local mail username for modemsquasher: {:?}",
                self.user
            )));
        }
        Ok(TEMPLATE.replace("@USER@", &self.user))
    }

    pub(super) fn modemsquasher_ready(&self) -> Result<bool> {
        let target = self.system_bin_dir.join("modemsquasher");
        let unit = self.systemd_etc_dir.join("system").join(UNIT);
        let expected_unit = self.modemsquasher_unit_contents()?;
        let installed = |path: &std::path::Path, mode| {
            path.symlink_metadata().is_ok_and(|m| {
                m.is_file() && m.mode() & 0o7777 == mode && (!self.allow_sudo || m.uid() == 0)
            })
        };
        Ok(installed(&target, 0o755)
            && installed(&unit, 0o644)
            && files_equal(&self.modemsquasher_source(), &target)
            && read_optional_file(&unit)? == expected_unit
            && self.is_enabled_state(UNIT).as_deref() == Some("enabled")
            && self.show_property(Some(UNIT), "ActiveState")?.as_deref() == Some("active"))
    }

    pub(super) fn install_modemsquasher(&self) -> Result<()> {
        // Stage each file on its destination filesystem. A running executable can
        // be replaced atomically. The unit always executes the root-owned copy.
        let script = r#"set -eu
mkdir -p -- "$2" "$3"
bin=$(mktemp "$2/.modemsquasher.XXXXXXXX")
trap 'rm -f -- "$bin"' EXIT
unit=$(mktemp "$3/.modemsquasher.service.XXXXXXXX")
trap 'rm -f -- "$bin" "$unit"' EXIT
install -m 0755 -- "$1" "$bin"
cat > "$unit"
chmod 0644 "$unit"
mv -fT -- "$bin" "$2/modemsquasher"
mv -fT -- "$unit" "$3/modemsquasher.service"
if command -v restorecon >/dev/null && [ "$5" = live ]; then
    restorecon -- "$2/modemsquasher" "$3/modemsquasher.service"
fi
"$4" daemon-reload
"$4" enable modemsquasher.service
"$4" restart modemsquasher.service"#;
        let mut cmd = if self.allow_sudo {
            let mut cmd = Command::new("sudo");
            cmd.args(["--", "sh"]);
            cmd
        } else {
            Command::new("sh")
        };
        let mut child = cmd
            .args(["-c", script, "_"])
            .arg(self.modemsquasher_source())
            .arg(&self.system_bin_dir)
            .arg(self.systemd_etc_dir.join("system"))
            .arg(&self.systemctl_bin)
            .arg(if self.allow_sudo { "live" } else { "test" })
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| Error(format!("start modemsquasher installation: {e}")))?;
        let unit_contents = self.modemsquasher_unit_contents()?;
        let write = child
            .stdin
            .take()
            .expect("piped stdin")
            .write_all(unit_contents.as_bytes());
        let status = child
            .wait()
            .map_err(|e| Error(format!("wait for installation: {e}")))?;
        if !status.success() {
            return Err(Error(format!(
                "modemsquasher installation exited with {status}"
            )));
        }
        write.map_err(|e| Error(format!("write unit: {e}")))
    }
}
