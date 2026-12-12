use super::{CONF_HEADER, Systemd, binary_exists, read_optional_file};
use crate::error::{Error, Result};
use std::fs;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub(super) const SWAP_UNIT: &str = "var-swap-swapfile.swap";
pub(super) const DEFAULT_SWAP_DIR: &str = "/var/swap";
const SWAP_FILENAME: &str = "swapfile";
pub(super) const DEFAULT_SWAP_SIZE_BYTES: u64 = 8 * 1024 * 1024 * 1024;
pub(super) const DEFAULT_MIN_FREE_BYTES: u64 = 12 * 1024 * 1024 * 1024;

impl Systemd {
    /// Path to `/etc/systemd/system/var-swap-swapfile.swap`.
    pub fn emergency_swap_unit_path(&self) -> PathBuf {
        self.systemd_etc_dir.join("system").join(SWAP_UNIT)
    }

    /// Path to `/var/swap/swapfile`.
    pub fn emergency_swap_file_path(&self) -> PathBuf {
        self.swap_dir.join(SWAP_FILENAME)
    }

    /// Expected contents of `var-swap-swapfile.swap`.
    pub fn emergency_swap_unit_contents(&self) -> String {
        format!(
            "{CONF_HEADER}\n\
[Unit]\n\
Description=Emergency NVMe Swap File (/var/swap/swapfile)\n\
\n\
[Swap]\n\
What={}\n\
Priority=10\n\
\n\
[Install]\n\
WantedBy=swap.target\n",
            self.emergency_swap_file_path().display()
        )
    }

    pub(super) fn emergency_swap_skip_reason(&self) -> Option<String> {
        if !binary_exists(&self.mkswap_bin, "--version") {
            return Some("mkswap not installed".into());
        }
        if !self.emergency_swap_file_path().is_file()
            && self.min_free_bytes_for_swap > 0
            && available_bytes_on(&self.swap_dir)
                .is_some_and(|avail| avail < self.min_free_bytes_for_swap)
        {
            return Some("insufficient free disk space for 8 GiB emergency swapfile".into());
        }
        None
    }

    pub(super) fn emergency_swap_ready(&self) -> Result<bool> {
        let unit_ok = read_optional_file(&self.emergency_swap_unit_path())?
            == self.emergency_swap_unit_contents();
        let file_ok = self
            .emergency_swap_file_path()
            .symlink_metadata()
            .is_ok_and(|m| {
                m.is_file()
                    && (m.mode() & 0o7777) == 0o600
                    && m.len() == self.swap_size_bytes
                    && (!self.allow_sudo || m.uid() == 0)
            });
        let enabled = self.is_enabled_state(SWAP_UNIT).as_deref() == Some("enabled");
        let active = self
            .show_property(Some(SWAP_UNIT), "ActiveState")?
            .as_deref()
            == Some("active");
        Ok(unit_ok && file_ok && enabled && active)
    }

    pub(super) fn apply_emergency_swap(&self) -> Result<()> {
        let unit_contents = self.emergency_swap_unit_contents();
        let swapfile = self.emergency_swap_file_path();
        let unit_dir = self.systemd_etc_dir.join("system");

        if self.allow_sudo {
            let script = r#"set -eu
swap_dir="$1"
swapfile="$2"
size_bytes="$3"
unit_dir="$4"
unit_name="$5"
systemctl_bin="$6"

needs_create=0
if [ ! -f "$swapfile" ] || [ -L "$swapfile" ]; then
    needs_create=1
else
    actual_size=$(stat -c %s -- "$swapfile" 2>/dev/null || echo 0)
    actual_mode=$(stat -c %a -- "$swapfile" 2>/dev/null || echo 0)
    actual_type=$(blkid -o value -s TYPE -- "$swapfile" 2>/dev/null || true)
    if [ "$actual_size" != "$size_bytes" ] || [ "$actual_mode" != "600" ] || [ "$actual_type" != "swap" ]; then
        needs_create=1
    fi
fi

if [ "$needs_create" = "1" ]; then
    swapoff -- "$swapfile" 2>/dev/null || true
    rm -f -- "$swapfile"
    parent=$(dirname -- "$swap_dir")
    fstype=$(stat -f -c %T -- "$parent" 2>/dev/null || echo unknown)
    if [ "$fstype" = "btrfs" ]; then
        if [ ! -d "$swap_dir" ]; then
            btrfs subvolume create "$swap_dir" >/dev/null
        fi
        size_kib=$((size_bytes / 1024))
        btrfs filesystem mkswapfile --size "${size_kib}k" "$swapfile" >/dev/null
    else
        mkdir -p -- "$swap_dir"
        if [ "$size_bytes" -ge 1048576 ]; then
            dd if=/dev/zero of="$swapfile" bs=1M count=$((size_bytes / 1048576)) status=none
        else
            dd if=/dev/zero of="$swapfile" bs=1024 count=$((size_bytes / 1024)) status=none
        fi
        chmod 0600 -- "$swapfile"
        mkswap "$swapfile" >/dev/null
    fi
fi
chmod 0755 -- "$swap_dir"

if command -v semanage >/dev/null; then
    semanage fcontext -a -t swapfile_t "$swap_dir(/.*)?" 2>/dev/null || semanage fcontext -m -t swapfile_t "$swap_dir(/.*)?" || true
fi
if command -v restorecon >/dev/null; then
    restorecon -RF -- "$swap_dir" || true
fi
if command -v chcon >/dev/null; then
    chcon -t swapfile_t -- "$swapfile" 2>/dev/null || true
fi

mkdir -p -- "$unit_dir"
unit=$(mktemp "$unit_dir/.$unit_name.XXXXXXXX")
trap 'rm -f -- "$unit"' EXIT
cat > "$unit"
chmod 0644 -- "$unit"
mv -fT -- "$unit" "$unit_dir/$unit_name"
if command -v restorecon >/dev/null; then
    restorecon -- "$unit_dir/$unit_name" || true
fi

"$systemctl_bin" daemon-reload
"$systemctl_bin" enable --now "$unit_name""#;

            let mut child = Command::new("sudo")
                .args(["--", "sh", "-c", script, "_"])
                .arg(&self.swap_dir)
                .arg(&swapfile)
                .arg(self.swap_size_bytes.to_string())
                .arg(&unit_dir)
                .arg(SWAP_UNIT)
                .arg(&self.systemctl_bin)
                .stdin(Stdio::piped())
                .spawn()
                .map_err(|e| Error(format!("start nvme-emergency-swap setup: {e}")))?;

            let write = child
                .stdin
                .take()
                .expect("piped stdin")
                .write_all(unit_contents.as_bytes());
            let status = child
                .wait()
                .map_err(|e| Error(format!("wait for nvme-emergency-swap setup: {e}")))?;
            if !status.success() {
                return Err(Error(format!(
                    "nvme-emergency-swap setup exited with {status}"
                )));
            }
            write.map_err(|e| Error(format!("write emergency swap unit: {e}")))?;
            return Ok(());
        }

        fs::create_dir_all(&self.swap_dir)
            .map_err(|e| Error(format!("create {}: {e}", self.swap_dir.display())))?;
        fs::set_permissions(&self.swap_dir, fs::Permissions::from_mode(0o755))
            .map_err(|e| Error(format!("chmod {}: {e}", self.swap_dir.display())))?;
        let size = usize::try_from(self.swap_size_bytes)
            .map_err(|_| Error("swap size overflows usize in test mode".into()))?;
        fs::write(&swapfile, vec![0u8; size])
            .map_err(|e| Error(format!("write {}: {e}", swapfile.display())))?;
        fs::set_permissions(&swapfile, fs::Permissions::from_mode(0o600))
            .map_err(|e| Error(format!("chmod {}: {e}", swapfile.display())))?;

        fs::create_dir_all(&unit_dir)
            .map_err(|e| Error(format!("create {}: {e}", unit_dir.display())))?;
        fs::write(self.emergency_swap_unit_path(), &unit_contents)
            .map_err(|e| Error(format!("write emergency swap unit: {e}")))?;

        self.run_systemctl(&["daemon-reload"])?;
        self.run_systemctl(&["enable", "--now", SWAP_UNIT])
    }

    pub(super) fn remove_emergency_swap(&self) -> Result<()> {
        let swapfile = self.emergency_swap_file_path();
        let unit_dir = self.systemd_etc_dir.join("system");

        if self.allow_sudo {
            let script = r#"set -eu
swap_dir="$1"
swapfile="$2"
unit_name="$3"
systemctl_bin="$4"
unit_dir="$5"

"$systemctl_bin" disable --now "$unit_name" 2>/dev/null || true
rm -f -- "$swapfile" "$unit_dir/$unit_name"
if [ -d "$swap_dir" ]; then
    btrfs subvolume delete "$swap_dir" >/dev/null 2>&1 || rmdir "$swap_dir" 2>/dev/null || true
fi
"$systemctl_bin" daemon-reload"#;

            let status = Command::new("sudo")
                .args(["--", "sh", "-c", script, "_"])
                .arg(&self.swap_dir)
                .arg(&swapfile)
                .arg(SWAP_UNIT)
                .arg(&self.systemctl_bin)
                .arg(&unit_dir)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|e| Error(format!("remove nvme-emergency-swap: {e}")))?;
            if !status.success() {
                return Err(Error(format!(
                    "nvme-emergency-swap removal exited with {status}"
                )));
            }
            return Ok(());
        }

        let _ = self.run_systemctl(&["disable", "--now", SWAP_UNIT]);
        remove_if_exists(&self.emergency_swap_unit_path())?;
        remove_if_exists(&swapfile)?;
        let _ = fs::remove_dir(&self.swap_dir);
        self.run_systemctl(&["daemon-reload"])
    }
}

fn available_bytes_on(path: &Path) -> Option<u64> {
    let mut probe = path;
    while !probe.exists() {
        probe = probe.parent()?;
    }
    let out = Command::new("df").arg("-PB1").arg(probe).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let data_line = stdout.lines().nth(1)?;
    data_line.split_whitespace().nth(3)?.parse::<u64>().ok()
}

fn remove_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(Error(format!("remove {}: {err}", path.display()))),
    }
}
