//! Real systemd backend: manages reboot-reliability drop-ins in `/etc/systemd/system.conf.d/`
//! and `/etc/systemd/system/ModemManager.service.d/`, reloads systemd with `systemctl daemon-reload`,
//! and verifies live effective properties via `systemctl show`. Reads need no root; writes fall
//! back to `sudo` when permission is required.

mod bestlinkd_shaper;
mod emergency_swap;
mod modemsquasher;

use super::Prefs;
use crate::error::{Error, Result};
use crate::settings::SYSTEMD_SCHEMA;
use crate::value::Value;
use std::borrow::Cow;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DEFAULT_SYSTEMD_ETC: &str = "/etc/systemd";
const DROPIN_NAME: &str = "99-lnxmaster.conf";
const CONF_HEADER: &str = "# Managed by lnxmaster";
const MODEMMANAGER_UNIT: &str = "ModemManager.service";
const MODEMMANAGER_TIMEOUT: &str = "10s";
const MODEMMANAGER_FAILURE_MODE: &str = "terminate";
const IRQBALANCE_UNIT: &str = "irqbalance.service";
const IRQBALANCE_BIN: &str = "/usr/sbin/irqbalance";
const FPRINTD_UNIT: &str = "fprintd.service";
const FPRINTD_BIN: &str = "/usr/libexec/fprintd";
const DEFAULT_EFI_PSTORE_PARAM: &str = "/sys/module/efi_pstore/parameters/pstore_disable";
const DEFAULT_KERNEL_CMDLINE: &str = "/etc/kernel/cmdline";
const EFI_PSTORE_CMDLINE_ARG: &str = "efi_pstore.pstore_disable=0";
const DEFAULT_DCONF_DB_DIR: &str = "/etc/dconf/db";
const GDM_POWER_CONF_NAME: &str = "99-lnxmaster-power";
const LOCALSEARCH_USER_UNITS: &[&str] = &[
    "localsearch-3.service",
    "localsearch-control-3.service",
    "localsearch-writeback-3.service",
];
const TRACKER3_CACHE_REL: &str = ".cache/tracker3";
const IRQBALANCE_BANNED_MODULES: &[&str] = &[
    "intel-lpss",
    "i2c_designware",
    "i801_smbus",
    "acpi",
    "INTC",
    "INT34",
];
const GETTY_TEMPLATE_UNIT: &str = "getty@.service";
const GETTY_TTY9_UNIT: &str = "getty@tty9.service";
const KMSCON_TEMPLATE_UNIT: &str = "kmsconvt@.service";
const KMSCON_TTY2_UNIT: &str = "kmsconvt@tty2.service";
const KMSCON_TTY3_UNIT: &str = "kmsconvt@tty3.service";
const KMSCON_TTY9_UNIT: &str = "kmsconvt@tty9.service";
const KMSCON_TTY10_UNIT: &str = "kmsconvt@tty10.service";
const BARELAND_VT3_UNIT: &str = "bareland-vt3.service";
const GAMESCOPE_VT10_UNIT: &str = "gamescope-vt10.service";
const DEFAULT_SYSTEM_BARELAND_BIN: &str = "/usr/local/bin/bareland";
const DEFAULT_BARELAND_VT3_BIN: &str = "/usr/local/bin/bareland-vt3";
const DEFAULT_GAMESCOPE_BIN: &str = "/usr/bin/gamescope";
const DEFAULT_STEAM_BIN: &str = "/usr/bin/steam";
const DEFAULT_GAMESCOPE_VT10_BIN: &str = "/usr/local/bin/gamescope-vt10";
const DEFAULT_STEAMOS_SESSION_SELECT_BIN: &str = "/usr/local/bin/steamos-session-select";
const DEFAULT_VT_ISSUE_DIR: &str = "/etc/bareland-vt";
const DEFAULT_ZRAM_GENERATOR_BIN: &str = "/usr/lib/systemd/system-generators/zram-generator";
const ZRAM_GENERATOR_CONF: &str = "zram-generator.conf";
const DEFAULT_URESOURCED_CONF: &str = "/etc/uresourced.conf";
const URESOURCED_UNIT: &str = "uresourced.service";
const DEFAULT_THP_DEFRAG_SYSFS: &str = "/sys/kernel/mm/transparent_hugepage/defrag";
const DEFAULT_TMPFILES_DIR: &str = "/etc/tmpfiles.d";
const THP_TMPFILES_NAME: &str = "99-lnxmaster-thp.conf";
const STALE_USER_SLICE_CONTROL_FILES: &[&str] = &["50-MemoryMin.conf", "50-MemoryLow.conf"];
const URESOURCED_MEMORY_SETTINGS: &[(&str, &str, &str)] = &[
    ("Global", "MaxMemoryMin", "15%"),
    ("Global", "MaxMemoryLow", "20%"),
    ("ActiveUser", "MemoryMin", "1536M"),
    ("ActiveUser", "MemoryLow", "2560M"),
    ("SessionSlice", "MemoryMin", "1536M"),
    ("SessionSlice", "MemoryLow", "2560M"),
];
const DESKTOP_INPUT_PRIORITY_DROPINS: &[(&str, &str)] = &[
    (
        "org.gnome.Shell@.service.d",
        "CPUWeight=500\nIOWeight=500\nMemoryMin=1G\nMemoryLow=2G\n",
    ),
    (
        "lnxmac.service.d",
        "Slice=session.slice\nCPUWeight=500\nIOWeight=500\nMemoryMin=16M\nMemoryLow=32M\n",
    ),
    (
        "nippled.service.d",
        "Slice=session.slice\nCPUWeight=500\nIOWeight=500\nMemoryMin=16M\nMemoryLow=32M\n",
    ),
];

const VT_PLACEHOLDER_SLOTS: &[(u8, &str, &str, &str)] = &[
    (
        4,
        "macOS",
        "macOS KVM VM (placeholder)",
        "Planned: ~/Projects/macvm fullscreen KVM session",
    ),
    (
        5,
        "Windows",
        "Windows KVM/QEMU VM (placeholder)",
        "Planned: fullscreen Windows KVM/QEMU session",
    ),
    (
        6,
        "telemetry",
        "Engine Room / Telemetry",
        "Log in and run: bareland vt telemetry",
    ),
    (
        7,
        "kiosk",
        "Burner / Demo Kiosk",
        "Log in and run: bareland --backend udev --kiosk",
    ),
    (
        8,
        "kmscon",
        "kmscon HiDPI DRM Console",
        "Humane text console (zero Wayland, zero GNOME)",
    ),
    (
        9,
        "raw TTY",
        "RAW LINUX TEXT TTY RESCUE SHELL",
        "Pure kernel fbcon + agetty (zero kmscon, zero DRM/Wayland)",
    ),
];

#[derive(Debug)]
pub struct Systemd {
    systemd_etc_dir: PathBuf,
    local_bin_dir: PathBuf,
    system_bin_dir: PathBuf,
    systemctl_bin: PathBuf,
    bareland_bin: PathBuf,
    system_bareland_bin: PathBuf,
    bareland_vt3_bin: PathBuf,
    gamescope_bin: PathBuf,
    steam_bin: PathBuf,
    gamescope_vt10_bin: PathBuf,
    steamos_session_select_bin: PathBuf,
    vt_issue_dir: PathBuf,
    zram_generator_bin: PathBuf,
    uresourced_conf: PathBuf,
    thp_defrag_sysfs: PathBuf,
    tmpfiles_dir: PathBuf,
    efi_pstore_param: PathBuf,
    kernel_cmdline_file: PathBuf,
    grubby_bin: PathBuf,
    dconf_db_dir: PathBuf,
    dconf_bin: PathBuf,
    swap_dir: PathBuf,
    mkswap_bin: PathBuf,
    swap_size_bytes: u64,
    min_free_bytes_for_swap: u64,
    user: String,
    home_dir: PathBuf,
    uid: u32,
    allow_sudo: bool,
}

impl Default for Systemd {
    fn default() -> Self {
        Self::new()
    }
}

impl Systemd {
    pub fn new() -> Self {
        let home_dir = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/root"));
        let user = std::env::var("SUDO_USER")
            .ok()
            .filter(|u| !u.is_empty() && u != "root")
            .or_else(|| std::env::var("USER").ok().filter(|u| !u.is_empty()))
            .unwrap_or_else(|| "root".into());
        let uid = current_uid(&home_dir);
        let bareland_bin = home_dir.join(".local/bin/bareland");
        Self {
            local_bin_dir: home_dir.join(".local/bin"),
            system_bin_dir: PathBuf::from("/usr/local/bin"),
            systemd_etc_dir: PathBuf::from(DEFAULT_SYSTEMD_ETC),
            systemctl_bin: PathBuf::from("systemctl"),
            bareland_bin,
            system_bareland_bin: PathBuf::from(DEFAULT_SYSTEM_BARELAND_BIN),
            bareland_vt3_bin: PathBuf::from(DEFAULT_BARELAND_VT3_BIN),
            gamescope_bin: PathBuf::from(DEFAULT_GAMESCOPE_BIN),
            steam_bin: PathBuf::from(DEFAULT_STEAM_BIN),
            gamescope_vt10_bin: PathBuf::from(DEFAULT_GAMESCOPE_VT10_BIN),
            steamos_session_select_bin: PathBuf::from(DEFAULT_STEAMOS_SESSION_SELECT_BIN),
            vt_issue_dir: PathBuf::from(DEFAULT_VT_ISSUE_DIR),
            zram_generator_bin: PathBuf::from(DEFAULT_ZRAM_GENERATOR_BIN),
            uresourced_conf: PathBuf::from(DEFAULT_URESOURCED_CONF),
            thp_defrag_sysfs: PathBuf::from(DEFAULT_THP_DEFRAG_SYSFS),
            tmpfiles_dir: PathBuf::from(DEFAULT_TMPFILES_DIR),
            efi_pstore_param: PathBuf::from(DEFAULT_EFI_PSTORE_PARAM),
            kernel_cmdline_file: PathBuf::from(DEFAULT_KERNEL_CMDLINE),
            grubby_bin: PathBuf::from("grubby"),
            dconf_db_dir: PathBuf::from(DEFAULT_DCONF_DB_DIR),
            dconf_bin: PathBuf::from("dconf"),
            swap_dir: PathBuf::from(emergency_swap::DEFAULT_SWAP_DIR),
            mkswap_bin: PathBuf::from("mkswap"),
            swap_size_bytes: emergency_swap::DEFAULT_SWAP_SIZE_BYTES,
            min_free_bytes_for_swap: emergency_swap::DEFAULT_MIN_FREE_BYTES,
            user,
            home_dir,
            uid,
            allow_sudo: true,
        }
    }

    /// Creates a backend isolated to `systemd_etc_dir` and a mock `systemctl` binary, never
    /// touching host `/etc/systemd` or invoking `sudo`.
    pub fn with_test_env(
        systemd_etc_dir: impl Into<PathBuf>,
        systemctl_bin: impl Into<PathBuf>,
    ) -> Self {
        let etc = systemd_etc_dir.into();
        Self {
            bareland_bin: etc.join("no-bareland-bin"),
            system_bareland_bin: etc.join("usr-local-bin/bareland"),
            bareland_vt3_bin: etc.join("usr-local-bin/bareland-vt3"),
            gamescope_bin: etc.join("no-gamescope-bin"),
            steam_bin: etc.join("no-steam-bin"),
            gamescope_vt10_bin: etc.join("usr-local-bin/gamescope-vt10"),
            steamos_session_select_bin: etc.join("usr-local-bin/steamos-session-select"),
            vt_issue_dir: etc.join("bareland-vt"),
            zram_generator_bin: etc.join("no-zram-generator"),
            uresourced_conf: etc.join("no-uresourced.conf"),
            thp_defrag_sysfs: etc.join("no-thp-defrag"),
            tmpfiles_dir: etc.join("tmpfiles.d"),
            efi_pstore_param: etc.join("no-efi-pstore-param"),
            kernel_cmdline_file: etc.join("no-kernel-cmdline"),
            grubby_bin: etc.join("no-grubby"),
            dconf_db_dir: etc.join("no-dconf-db"),
            dconf_bin: etc.join("no-dconf"),
            swap_dir: etc.join("var-swap"),
            mkswap_bin: etc.join("no-mkswap"),
            swap_size_bytes: 4096,
            min_free_bytes_for_swap: 0,
            local_bin_dir: etc.join("local-bin"),
            system_bin_dir: etc.join("usr-local-bin"),
            systemd_etc_dir: etc,
            systemctl_bin: systemctl_bin.into(),
            user: "testuser".into(),
            home_dir: PathBuf::from("/home/testuser"),
            uid: 1000,
            allow_sudo: false,
        }
    }

    /// Configures a test bareland binary path and user identity for `vt3-bareland` tests.
    pub fn with_bareland_env(
        mut self,
        bareland_bin: impl Into<PathBuf>,
        user: impl Into<String>,
        home_dir: impl Into<PathBuf>,
        uid: u32,
    ) -> Self {
        self.bareland_bin = bareland_bin.into();
        self.user = user.into();
        self.home_dir = home_dir.into();
        self.uid = uid;
        self
    }

    /// Configures test gamescope and steam binary paths for `vt10-gamescope` tests.
    pub fn with_gamescope_env(
        mut self,
        gamescope_bin: impl Into<PathBuf>,
        steam_bin: impl Into<PathBuf>,
        user: impl Into<String>,
        home_dir: impl Into<PathBuf>,
        uid: u32,
    ) -> Self {
        self.gamescope_bin = gamescope_bin.into();
        self.steam_bin = steam_bin.into();
        self.user = user.into();
        self.home_dir = home_dir.into();
        self.uid = uid;
        self
    }

    /// Configures a test `zram-generator` binary path for `zram-zstd` tests.
    pub fn with_zram_generator(mut self, bin: impl Into<PathBuf>) -> Self {
        self.zram_generator_bin = bin.into();
        self
    }

    /// Configures a test `/etc/uresourced.conf` path for `desktop-input-priority` tests.
    pub fn with_uresourced_conf(mut self, path: impl Into<PathBuf>) -> Self {
        self.uresourced_conf = path.into();
        self
    }

    /// Configures test sysfs and tmpfiles.d paths for `thp-defrag-defer` tests.
    pub fn with_thp_defrag_env(
        mut self,
        sysfs_path: impl Into<PathBuf>,
        tmpfiles_dir: impl Into<PathBuf>,
    ) -> Self {
        self.thp_defrag_sysfs = sysfs_path.into();
        self.tmpfiles_dir = tmpfiles_dir.into();
        self
    }

    /// Configures an isolated home directory for `disable-localsearch` tests.
    pub fn with_home_dir(mut self, home_dir: impl Into<PathBuf>) -> Self {
        self.home_dir = home_dir.into();
        self
    }

    /// Configures isolated paths and `grubby` binary for `efi-pstore-enable` tests.
    pub fn with_efi_pstore_env(
        mut self,
        efi_pstore_param: impl Into<PathBuf>,
        kernel_cmdline_file: impl Into<PathBuf>,
        grubby_bin: impl Into<PathBuf>,
    ) -> Self {
        self.efi_pstore_param = efi_pstore_param.into();
        self.kernel_cmdline_file = kernel_cmdline_file.into();
        self.grubby_bin = grubby_bin.into();
        self
    }

    /// Configures isolated `/etc/dconf/db` directory and `dconf` binary for `gdm-no-suspend` tests.
    pub fn with_dconf_env(
        mut self,
        dconf_db_dir: impl Into<PathBuf>,
        dconf_bin: impl Into<PathBuf>,
    ) -> Self {
        self.dconf_db_dir = dconf_db_dir.into();
        self.dconf_bin = dconf_bin.into();
        self
    }

    /// Path to `/etc/dconf/db/gdm.d/99-lnxmaster-power`.
    pub fn gdm_power_conf_path(&self) -> PathBuf {
        self.dconf_db_dir.join("gdm.d").join(GDM_POWER_CONF_NAME)
    }

    /// Expected contents of `/etc/dconf/db/gdm.d/99-lnxmaster-power`.
    pub fn gdm_power_conf_contents(&self) -> String {
        format!(
            "{CONF_HEADER}\n\
[org/gnome/settings-daemon/plugins/power]\n\
sleep-inactive-ac-type='nothing'\n\
sleep-inactive-battery-type='nothing'\n"
        )
    }

    fn run_grubby_with_sudo(&self, args: &[&str]) -> Result<()> {
        let status = Command::new("sudo")
            .arg("--")
            .arg(&self.grubby_bin)
            .args(args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| Error(format!("failed to run sudo grubby: {err}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo grubby exited with {status}")))
        }
    }

    fn apply_efi_pstore(&self, enable: bool) -> Result<()> {
        let arg_flag = if enable {
            format!("--args={EFI_PSTORE_CMDLINE_ARG}")
        } else {
            format!("--remove-args={EFI_PSTORE_CMDLINE_ARG}")
        };
        let args = ["--update-kernel=ALL", arg_flag.as_str()];
        // Fedora's /usr/bin/grubby script has no `set -e` and exits 0 even after
        // Permission denied errors, so elevate proactively when cmdline is not writable.
        let cmdline_unwritable = fs::OpenOptions::new()
            .write(true)
            .open(&self.kernel_cmdline_file)
            .is_err();
        if self.allow_sudo && cmdline_unwritable {
            return self.run_grubby_with_sudo(&args);
        }

        let output = Command::new(&self.grubby_bin)
            .args(args)
            .output()
            .map_err(|err| Error(format!("failed to run grubby: {err}")))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if self.allow_sudo && looks_like_permission_error(&stderr) {
            return self.run_grubby_with_sudo(&args);
        }
        if stderr.is_empty() {
            Err(Error(format!("grubby exited with {}", output.status)))
        } else {
            Err(Error(stderr))
        }
    }

    fn gdm_dconf_is_current(&self) -> Result<bool> {
        let conf_path = self.gdm_power_conf_path();
        if read_optional_file(&conf_path)? != self.gdm_power_conf_contents() {
            return Ok(false);
        }
        let compiled_path = self.dconf_db_dir.join("gdm");
        let Ok(conf_meta) = fs::metadata(&conf_path) else {
            return Ok(false);
        };
        let Ok(compiled_meta) = fs::metadata(&compiled_path) else {
            return Ok(false);
        };
        let Ok(conf_mtime) = conf_meta.modified() else {
            return Ok(false);
        };
        let Ok(compiled_mtime) = compiled_meta.modified() else {
            return Ok(false);
        };
        Ok(compiled_mtime >= conf_mtime)
    }

    fn run_dconf_update(&self) -> Result<()> {
        let output = Command::new(&self.dconf_bin)
            .arg("update")
            .output()
            .map_err(|err| Error(format!("failed to run dconf update: {err}")))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if self.allow_sudo && looks_like_permission_error(&stderr) {
            let status = Command::new("sudo")
                .arg("--")
                .arg(&self.dconf_bin)
                .arg("update")
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|err| Error(format!("failed to run sudo dconf update: {err}")))?;
            if status.success() {
                return Ok(());
            }
            return Err(Error(format!("sudo dconf update exited with {status}")));
        }
        if stderr.is_empty() {
            Err(Error(format!("dconf update exited with {}", output.status)))
        } else {
            Err(Error(stderr))
        }
    }

    fn apply_gdm_no_suspend(&self, enable: bool) -> Result<()> {
        let conf_path = self.gdm_power_conf_path();
        let dir = conf_path
            .parent()
            .ok_or_else(|| Error(format!("invalid path: {}", conf_path.display())))?;
        let contents = self.gdm_power_conf_contents();

        let direct_res = if enable {
            write_file_direct(dir, &conf_path, &contents)
        } else {
            match fs::remove_file(&conf_path) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
                Err(err) => Err(err),
            }
        };

        match direct_res {
            Ok(()) => self.run_dconf_update(),
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                let status = if enable {
                    Command::new("sudo")
                        .args([
                            "--",
                            "sh",
                            "-c",
                            "umask 022 && mkdir -p -- \"$1\" && tmp=$(mktemp \"$2.XXXXXX\") && printf '%s' \"$3\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$2\" && \"$4\" update",
                            "_",
                        ])
                        .arg(dir)
                        .arg(&conf_path)
                        .arg(&contents)
                        .arg(&self.dconf_bin)
                        .stdin(Stdio::inherit())
                        .stdout(Stdio::inherit())
                        .stderr(Stdio::inherit())
                        .status()
                } else {
                    Command::new("sudo")
                        .args([
                            "--",
                            "sh",
                            "-c",
                            "rm -f -- \"$1\" && \"$2\" update",
                            "_",
                        ])
                        .arg(&conf_path)
                        .arg(&self.dconf_bin)
                        .stdin(Stdio::inherit())
                        .stdout(Stdio::inherit())
                        .stderr(Stdio::inherit())
                        .status()
                }
                .map_err(|e| Error(format!("failed to run sudo: {e}")))?;
                if status.success() {
                    Ok(())
                } else {
                    Err(Error(format!("sudo exited with {status}")))
                }
            }
            Err(err) => Err(Error(format!(
                "failed to update {}: {err}",
                conf_path.display()
            ))),
        }
    }

    /// Path to `~/.cache/tracker3`.
    pub fn tracker3_cache_dir(&self) -> PathBuf {
        self.home_dir.join(TRACKER3_CACHE_REL)
    }

    fn user_systemd_unit_link(&self, unit: &str) -> PathBuf {
        self.home_dir.join(".config/systemd/user").join(unit)
    }

    fn user_unit_installed(&self, unit: &str) -> bool {
        match Command::new(&self.systemctl_bin)
            .args(["--user", "list-unit-files", "--no-legend", unit])
            .output()
        {
            Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
                .lines()
                .any(|line| line.split_whitespace().next() == Some(unit)),
            _ => false,
        }
    }

    fn installed_localsearch_units(&self) -> Vec<&'static str> {
        LOCALSEARCH_USER_UNITS
            .iter()
            .copied()
            .filter(|unit| self.user_unit_installed(unit))
            .collect()
    }

    fn user_unit_is_enabled_state(&self, unit: &str) -> Option<String> {
        let out = Command::new(&self.systemctl_bin)
            .args(["--user", "is-enabled", unit])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if text.is_empty() { None } else { Some(text) }
    }

    fn user_unit_is_masked(&self, unit: &str) -> bool {
        let link = self.user_systemd_unit_link(unit);
        if fs::read_link(&link).is_ok_and(|target| target == Path::new("/dev/null")) {
            return true;
        }
        self.user_unit_is_enabled_state(unit).as_deref() == Some("masked")
    }

    fn user_unit_is_active(&self, unit: &str) -> bool {
        let Ok(out) = Command::new(&self.systemctl_bin)
            .args(["--user", "is-active", unit])
            .output()
        else {
            return false;
        };
        matches!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "active" | "activating"
        )
    }

    fn run_user_systemctl(&self, args: &[&str]) -> Result<()> {
        let output = Command::new(&self.systemctl_bin)
            .arg("--user")
            .args(args)
            .output()
            .map_err(|err| {
                Error(format!(
                    "failed to run systemctl --user {}: {err}",
                    args.join(" ")
                ))
            })?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if stderr.is_empty() {
            Err(Error(format!(
                "systemctl --user {} exited with {}",
                args.join(" "),
                output.status
            )))
        } else {
            Err(Error(stderr))
        }
    }

    fn apply_disable_localsearch(&self, disable: bool) -> Result<()> {
        let units = self.installed_localsearch_units();
        if disable {
            for unit in units {
                self.run_user_systemctl(&["mask", "--now", unit])?;
            }
            let cache_dir = self.tracker3_cache_dir();
            match fs::remove_dir_all(&cache_dir) {
                Ok(()) => {}
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(Error(format!(
                        "failed to remove {}: {err}",
                        cache_dir.display()
                    )));
                }
            }
        } else {
            for unit in units {
                self.run_user_systemctl(&["unmask", unit])?;
            }
        }
        Ok(())
    }

    /// Configures isolated swap path, `mkswap` binary, size, and free-space guard for
    /// `nvme-emergency-swap` tests.
    pub fn with_emergency_swap_env(
        mut self,
        swap_dir: impl Into<PathBuf>,
        mkswap_bin: impl Into<PathBuf>,
        swap_size_bytes: u64,
        min_free_bytes: u64,
    ) -> Self {
        self.swap_dir = swap_dir.into();
        self.mkswap_bin = mkswap_bin.into();
        self.swap_size_bytes = swap_size_bytes;
        self.min_free_bytes_for_swap = min_free_bytes;
        self
    }

    /// Path to `/etc/systemd/zram-generator.conf`.
    pub fn zram_generator_conf(&self) -> PathBuf {
        self.systemd_etc_dir.join(ZRAM_GENERATOR_CONF)
    }

    /// Expected contents of `/etc/systemd/zram-generator.conf` for `zram-zstd`.
    pub fn zram_generator_conf_contents(&self) -> String {
        format!(
            "{CONF_HEADER}\n[zram0]\nzram-size = ram\ncompression-algorithm = zstd\nswap-priority = 100\n"
        )
    }

    /// Path to `/etc/systemd/user/<unit_dir>/99-lnxmaster.conf`.
    pub fn desktop_input_priority_dropin(&self, unit_dir: &str) -> PathBuf {
        self.systemd_etc_dir
            .join("user")
            .join(unit_dir)
            .join(DROPIN_NAME)
    }

    /// Expected contents of a `desktop-input-priority` user service drop-in.
    pub fn desktop_input_priority_contents(&self, body: &str) -> String {
        format!("{CONF_HEADER}\n[Service]\n{body}")
    }

    /// Path to `/etc/uresourced.conf` (or its test override).
    pub fn uresourced_conf(&self) -> &Path {
        &self.uresourced_conf
    }

    /// Path to a stale runtime control drop-in under `/etc/systemd/system.control/user.slice.d`.
    pub fn stale_user_slice_control_file(&self, name: &str) -> PathBuf {
        self.systemd_etc_dir
            .join("system.control")
            .join("user.slice.d")
            .join(name)
    }

    fn reload_user_daemon_best_effort(&self) {
        let _ = Command::new(&self.systemctl_bin)
            .args(["--user", "daemon-reload"])
            .output();
    }

    /// Path to `/etc/tmpfiles.d/99-lnxmaster-thp.conf`.
    pub fn thp_defrag_tmpfiles_path(&self) -> PathBuf {
        self.tmpfiles_dir.join(THP_TMPFILES_NAME)
    }

    /// Expected contents of `/etc/tmpfiles.d/99-lnxmaster-thp.conf`.
    pub fn thp_defrag_tmpfiles_contents(&self) -> String {
        format!("{CONF_HEADER}\nw {DEFAULT_THP_DEFRAG_SYSFS} - - - - defer\n")
    }

    fn apply_thp_defrag(&self, enable: bool) -> Result<()> {
        let tmpfiles_path = self.thp_defrag_tmpfiles_path();
        let mode = if enable { "defer" } else { "madvise" };
        let sysfs_value = format!("{mode}\n");

        let direct_res = if enable {
            let dir = tmpfiles_path
                .parent()
                .ok_or_else(|| Error(format!("invalid path: {}", tmpfiles_path.display())))?;
            write_file_direct(dir, &tmpfiles_path, &self.thp_defrag_tmpfiles_contents())
                .and_then(|()| fs::write(&self.thp_defrag_sysfs, &sysfs_value))
        } else {
            match fs::remove_file(&tmpfiles_path) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
                Err(err) => Err(err),
            }
            .and_then(|()| fs::write(&self.thp_defrag_sysfs, &sysfs_value))
        };

        match direct_res {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                let status = if enable {
                    let dir = tmpfiles_path.parent().ok_or_else(|| {
                        Error(format!("invalid path: {}", tmpfiles_path.display()))
                    })?;
                    Command::new("sudo")
                        .args([
                            "--",
                            "sh",
                            "-c",
                            "umask 022 && mkdir -p -- \"$1\" && tmp=$(mktemp \"$2.XXXXXX\") && printf '%s' \"$3\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$2\" && printf '%s' \"$4\" > \"$5\"",
                            "_",
                        ])
                        .arg(dir)
                        .arg(&tmpfiles_path)
                        .arg(self.thp_defrag_tmpfiles_contents())
                        .arg(&sysfs_value)
                        .arg(&self.thp_defrag_sysfs)
                        .stdin(Stdio::inherit())
                        .stdout(Stdio::inherit())
                        .stderr(Stdio::inherit())
                        .status()
                } else {
                    Command::new("sudo")
                        .args([
                            "--",
                            "sh",
                            "-c",
                            "rm -f -- \"$1\" && printf '%s' \"$2\" > \"$3\"",
                            "_",
                        ])
                        .arg(&tmpfiles_path)
                        .arg(&sysfs_value)
                        .arg(&self.thp_defrag_sysfs)
                        .stdin(Stdio::inherit())
                        .stdout(Stdio::inherit())
                        .stderr(Stdio::inherit())
                        .status()
                }
                .map_err(|e| Error(format!("failed to run sudo: {e}")))?;
                if status.success() {
                    Ok(())
                } else {
                    Err(Error(format!("sudo exited with {status}")))
                }
            }
            Err(err) => Err(Error(format!("failed to update thp-defrag-defer: {err}"))),
        }
    }

    pub fn system_conf_dropin(&self) -> PathBuf {
        self.systemd_etc_dir.join("system.conf.d").join(DROPIN_NAME)
    }

    pub fn modemmanager_dropin(&self) -> PathBuf {
        self.systemd_etc_dir
            .join("system")
            .join("ModemManager.service.d")
            .join(DROPIN_NAME)
    }

    pub fn irqbalance_dropin(&self) -> PathBuf {
        self.systemd_etc_dir
            .join("system")
            .join("irqbalance.service.d")
            .join(DROPIN_NAME)
    }

    pub fn irqbalance_dropin_contents(&self) -> String {
        let mut ban_args = String::new();
        for module in IRQBALANCE_BANNED_MODULES {
            ban_args.push_str(" --banmod=");
            ban_args.push_str(module);
        }
        format!(
            "{CONF_HEADER}\n[Service]\nExecStart=\nExecStart={IRQBALANCE_BIN} $IRQBALANCE_ARGS{ban_args}\n"
        )
    }

    pub fn fprintd_dropin(&self) -> PathBuf {
        self.systemd_etc_dir
            .join("system")
            .join("fprintd.service.d")
            .join(DROPIN_NAME)
    }

    pub fn fprintd_dropin_contents(&self) -> String {
        format!("{CONF_HEADER}\n[Service]\nExecStart=\nExecStart={FPRINTD_BIN} --no-timeout\n")
    }

    pub fn bareland_vt3_unit_path(&self) -> PathBuf {
        self.systemd_etc_dir.join("system").join(BARELAND_VT3_UNIT)
    }

    pub fn system_bareland_bin(&self) -> &Path {
        &self.system_bareland_bin
    }

    pub fn bareland_vt3_bin(&self) -> &Path {
        &self.bareland_vt3_bin
    }

    pub fn gamescope_vt10_unit_path(&self) -> PathBuf {
        self.systemd_etc_dir
            .join("system")
            .join(GAMESCOPE_VT10_UNIT)
    }

    pub fn gamescope_vt10_bin(&self) -> &Path {
        &self.gamescope_vt10_bin
    }

    pub fn steamos_session_select_bin(&self) -> &Path {
        &self.steamos_session_select_bin
    }

    pub fn vt_issue_path(&self, vt: u8) -> PathBuf {
        self.vt_issue_dir.join(format!("vt{vt}.issue"))
    }

    pub fn vt_placeholder_dropin(&self, vt: u8) -> PathBuf {
        let unit_dir = if vt == 9 {
            format!("getty@tty{vt}.service.d")
        } else {
            format!("kmsconvt@tty{vt}.service.d")
        };
        self.systemd_etc_dir
            .join("system")
            .join(unit_dir)
            .join(DROPIN_NAME)
    }

    pub fn vt_placeholder_dropin_contents(&self, vt: u8) -> String {
        let issue = self.vt_issue_path(vt);
        if vt == 9 {
            format!(
                "{CONF_HEADER}\n[Service]\nExecStart=\nExecStart=-/usr/sbin/agetty --noreset --noclear --issue-file {} - ${{TERM}}\n",
                issue.display()
            )
        } else {
            format!(
                "{CONF_HEADER}\n[Service]\nExecStart=\nExecStart=kmscon --vt=%I --no-switchvt --issue-path={}:/etc/issue\n",
                issue.display()
            )
        }
    }

    pub fn bareland_vt3_unit_contents(&self) -> String {
        // Keep XDG_SESSION_TYPE=tty in the unit so pam_systemd registers a TTY session in logind.
        // If a pre-login unit registers Type=wayland, GDM treats it as an existing graphical
        // session for the user and switches to it instead of starting GNOME on vt2.
        format!(
            "{CONF_HEADER}\n\
[Unit]\n\
Description=bareland HMI Wayland Compositor on tty3\n\
After=systemd-user-sessions.service plymouth-quit-wait.service\n\
Conflicts=getty@tty3.service kmsconvt@tty3.service\n\
\n\
[Service]\n\
Type=simple\n\
User={user}\n\
PAMName=login\n\
TTYPath=/dev/tty3\n\
TTYReset=yes\n\
TTYVHangup=yes\n\
TTYVTDisallocate=yes\n\
StandardInput=tty\n\
StandardOutput=journal\n\
StandardError=journal\n\
UtmpIdentifier=tty3\n\
UtmpMode=user\n\
Environment=HOME={home}\n\
Environment=PATH={home}/.local/bin:{home}/bin:/usr/local/bin:/usr/bin:/bin\n\
Environment=XDG_RUNTIME_DIR=/run/user/{uid}\n\
Environment=XDG_SESSION_TYPE=tty\n\
Environment=XDG_CURRENT_DESKTOP=bareland\n\
Environment=XDG_SESSION_DESKTOP=bareland\n\
Environment=BARELAND_XKB_LAYOUT=fi\n\
ExecStart={launcher}\n\
Restart=on-failure\n\
RestartSec=2\n\
\n\
[Install]\n\
WantedBy=multi-user.target\n",
            user = self.user,
            home = self.home_dir.display(),
            uid = self.uid,
            launcher = self.bareland_vt3_bin.display(),
        )
    }

    pub fn bareland_vt3_script_contents(&self) -> String {
        format!(
            "#!/bin/sh\n\
{CONF_HEADER}\n\
set -eu\n\
\n\
# Keep logind session Type=tty (set by the unit) so GDM starts GNOME on vt2,\n\
# while advertising Wayland to bareland and its child applications.\n\
export XDG_SESSION_TYPE=wayland\n\
unset DISPLAY WAYLAND_DISPLAY\n\
\n\
ACTIVE_VT_FILE=\"/sys/class/tty/tty0/active\"\n\
\n\
printf '\\033[2J\\033[H\\n  VT3  |  bareland HMI Wayland Compositor\\n  Standby (not started). Switch to VT3 (Ctrl+Alt+F3) to start.\\n' > /dev/tty3 2>/dev/null || true\n\
\n\
while [ \"$(cat \"$ACTIVE_VT_FILE\" 2>/dev/null || true)\" != \"tty3\" ]; do\n\
    sleep 0.5\n\
done\n\
\n\
# Give systemd-logind a moment to finish seat0 DRM master handoff to tty3.\n\
sleep 0.2\n\
exec {bin} --backend udev --autostart\n",
            bin = self.system_bareland_bin.display(),
        )
    }

    pub fn gamescope_vt10_unit_contents(&self) -> String {
        // Keep XDG_SESSION_TYPE=tty in the unit so pam_systemd registers a TTY session in logind.
        // If this pre-login unit registers Type=wayland, GDM treats vt10 as the user's existing
        // graphical session and switches to Steam Deck instead of starting GNOME on vt2.
        format!(
            "{CONF_HEADER}\n\
[Unit]\n\
Description=Steam Deck Game Mode (gamescope) on tty10\n\
After=systemd-user-sessions.service plymouth-quit-wait.service\n\
Conflicts=getty@tty10.service kmsconvt@tty10.service\n\
\n\
[Service]\n\
Type=simple\n\
User={user}\n\
PAMName=login\n\
TTYPath=/dev/tty10\n\
TTYReset=yes\n\
TTYVHangup=yes\n\
TTYVTDisallocate=yes\n\
StandardInput=tty\n\
StandardOutput=journal\n\
StandardError=journal\n\
UtmpIdentifier=tty10\n\
UtmpMode=user\n\
Environment=HOME={home}\n\
Environment=PATH={home}/.local/bin:{home}/bin:/usr/local/bin:/usr/bin:/bin\n\
Environment=XDG_RUNTIME_DIR=/run/user/{uid}\n\
Environment=DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/{uid}/bus\n\
Environment=XDG_SESSION_TYPE=tty\n\
Environment=XDG_CURRENT_DESKTOP=gamescope\n\
Environment=XDG_SESSION_DESKTOP=gamescope\n\
Environment=XKB_DEFAULT_LAYOUT=fi\n\
Environment=STEAM_MULTIPLE_XWAYLANDS=1\n\
Environment=ENABLE_GAMESCOPE_WSI=1\n\
ExecStart={bin}\n\
TimeoutStopSec=15s\n\
Restart=always\n\
RestartSec=2\n\
\n\
[Install]\n\
WantedBy=multi-user.target\n",
            user = self.user,
            home = self.home_dir.display(),
            uid = self.uid,
            bin = self.gamescope_vt10_bin.display(),
        )
    }

    pub fn gamescope_vt10_script_contents(&self) -> String {
        format!(
            "#!/bin/sh\n\
{CONF_HEADER}\n\
set -eu\n\
\n\
# Keep logind session Type=tty (set by the unit) so GDM starts GNOME on vt2,\n\
# while advertising Wayland inside gamescope and Steam.\n\
export XDG_SESSION_TYPE=wayland\n\
# Ensure gamescope takes DRM/KMS directly on tty10 rather than nesting under GNOME.\n\
unset DISPLAY WAYLAND_DISPLAY\n\
\n\
ACTIVE_VT_FILE=\"/sys/class/tty/tty0/active\"\n\
\n\
printf '\\033[2J\\033[H\\n  VT10  |  Steam Deck Game Mode (gamescope)\\n  Standby (Steam not running). Switch to VT10 (Ctrl+Alt+F10) to start.\\n' > /dev/tty10 2>/dev/null || true\n\
\n\
while [ \"$(cat \"$ACTIVE_VT_FILE\" 2>/dev/null || true)\" != \"tty10\" ]; do\n\
    sleep 0.5\n\
done\n\
\n\
# Give systemd-logind a moment to finish seat0 DRM master handoff to tty10.\n\
sleep 0.2\n\
printf '\\033[2J\\033[H\\n  VT10  |  Starting Steam Deck Game Mode (gamescope)...\\n  Ctrl+Alt+F2 returns to GNOME anytime. Power -> Switch to Desktop exits Steam.\\n' > /dev/tty10 2>/dev/null || true\n\
\n\
OUT_W=1920\n\
OUT_H=1080\n\
MODE=\"$(head -n 1 /sys/class/drm/card*-eDP-*/modes 2>/dev/null || head -n 1 /sys/class/drm/card*-*/modes 2>/dev/null || true)\"\n\
case \"$MODE\" in\n\
    *x*)\n\
        OUT_W=\"${{MODE%%x*}}\"\n\
        OUT_H=\"${{MODE#*x}}\"\n\
        OUT_H=\"${{OUT_H%%[^0-9]*}}\"\n\
        ;;\n\
esac\n\
\n\
# Use crisp 2x integer scaling on HiDPI panels (>= 2560px wide) for readable GamepadUI and higher FPS.\n\
if [ \"$OUT_W\" -ge 2560 ]; then\n\
    GAME_W=$((OUT_W / 2))\n\
    GAME_H=$((OUT_H / 2))\n\
else\n\
    GAME_W=\"$OUT_W\"\n\
    GAME_H=\"$OUT_H\"\n\
fi\n\
\n\
set +e\n\
{gamescope} \\\n\
    --backend drm \\\n\
    -e \\\n\
    -f \\\n\
    -W \"$OUT_W\" -H \"$OUT_H\" \\\n\
    -w \"$GAME_W\" -h \"$GAME_H\" \\\n\
    --adaptive-sync \\\n\
    --xwayland-count 2 \\\n\
    -- {steam} -gamepadui -steamos3 -steampal -steamdeck\n\
RC=$?\n\
set -e\n\
\n\
if [ \"$(cat \"$ACTIVE_VT_FILE\" 2>/dev/null || true)\" = \"tty10\" ]; then\n\
    if [ \"$RC\" -eq 0 ]; then\n\
        busctl call org.freedesktop.login1 /org/freedesktop/login1/seat/seat0 org.freedesktop.login1.Seat SwitchTo u 2 >/dev/null 2>&1 || true\n\
    else\n\
        printf '\\n  gamescope exited with status %d.\\n  Logs: journalctl -u gamescope-vt10 -b\\n  Press Ctrl+Alt+F2 for GNOME, retrying in 5s...\\n' \"$RC\" > /dev/tty10 2>/dev/null || true\n\
        sleep 5\n\
    fi\n\
fi\n",
            gamescope = self.gamescope_bin.display(),
            steam = self.steam_bin.display(),
        )
    }

    pub fn steamos_session_select_contents(&self) -> String {
        format!(
            "#!/bin/sh\n\
{CONF_HEADER}\n\
# Invoked by Steam Deck Game Mode 'Switch to Desktop' on non-SteamOS Linux.\n\
exec {} -shutdown\n",
            self.steam_bin.display(),
        )
    }

    fn is_installed(&self) -> bool {
        binary_exists(&self.systemctl_bin, "--version")
    }

    fn unit_installed(&self, unit: &str) -> bool {
        match Command::new(&self.systemctl_bin)
            .args(["list-unit-files", "--no-legend", unit])
            .output()
        {
            Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
                .lines()
                .any(|line| line.split_whitespace().next() == Some(unit)),
            _ => false,
        }
    }

    fn is_enabled_state(&self, unit: &str) -> Option<String> {
        let out = Command::new(&self.systemctl_bin)
            .args(["is-enabled", unit])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if text.is_empty() { None } else { Some(text) }
    }

    fn is_unit_masked(&self, unit: &str) -> bool {
        let link = self.systemd_etc_dir.join("system").join(unit);
        if fs::read_link(&link).is_ok_and(|target| target == Path::new("/dev/null")) {
            return true;
        }
        self.is_enabled_state(unit).as_deref() == Some("masked")
    }

    fn run_systemctl(&self, args: &[&str]) -> Result<()> {
        let output = Command::new(&self.systemctl_bin)
            .args(args)
            .output()
            .map_err(|err| Error(format!("failed to run systemctl {}: {err}", args.join(" "))))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if self.allow_sudo && looks_like_permission_error(&stderr) {
            let status = Command::new("sudo")
                .arg("--")
                .arg(&self.systemctl_bin)
                .args(args)
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|err| Error(format!("failed to run sudo systemctl: {err}")))?;
            if status.success() {
                return Ok(());
            }
            return Err(Error(format!(
                "sudo systemctl {} exited with {status}",
                args.join(" ")
            )));
        }
        if stderr.is_empty() {
            Err(Error(format!(
                "systemctl {} exited with {}",
                args.join(" "),
                output.status
            )))
        } else {
            Err(Error(stderr))
        }
    }

    fn apply_vt2_gnome_no_kmscon(&self) -> Result<()> {
        // Disable without --now so running lnxmaster from inside kmsconvt@tty2 does not kill
        // itself mid-apply; masking ensures autovt@tty2 never spawns kmscon on GDM's GNOME VT.
        if !self.allow_sudo {
            let _ = self.run_systemctl(&["disable", KMSCON_TTY2_UNIT]);
            return self.run_systemctl(&["mask", KMSCON_TTY2_UNIT]);
        }

        let script = "\"$1\" disable kmsconvt@tty2.service >/dev/null 2>&1 || true; \"$1\" mask kmsconvt@tty2.service";
        let status = Command::new("sudo")
            .args(["--", "sh", "-c", script, "_"])
            .arg(&self.systemctl_bin)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| Error(format!("failed to mask kmsconvt@tty2 via sudo: {err}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }

    fn apply_vt9_raw_getty(&self) -> Result<()> {
        let has_kmscon = self.unit_installed(KMSCON_TEMPLATE_UNIT);
        if !self.allow_sudo {
            if has_kmscon {
                let _ = self.run_systemctl(&["disable", "--now", KMSCON_TTY9_UNIT]);
                self.run_systemctl(&["mask", KMSCON_TTY9_UNIT])?;
            }
            return self.run_systemctl(&["enable", "--now", GETTY_TTY9_UNIT]);
        }

        let script = if has_kmscon {
            "\"$1\" disable --now kmsconvt@tty9.service >/dev/null 2>&1 || true; \"$1\" mask kmsconvt@tty9.service && \"$1\" enable --now getty@tty9.service"
        } else {
            "\"$1\" enable --now getty@tty9.service"
        };
        let status = Command::new("sudo")
            .args(["--", "sh", "-c", script, "_"])
            .arg(&self.systemctl_bin)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| Error(format!("failed to configure vt9 raw getty via sudo: {err}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }

    fn apply_vt3_bareland(&self) -> Result<()> {
        let unit_path = self.bareland_vt3_unit_path();
        let unit_dir = unit_path
            .parent()
            .ok_or_else(|| Error(format!("invalid unit path: {}", unit_path.display())))?;
        let bin_dir = self
            .system_bareland_bin
            .parent()
            .ok_or_else(|| Error("invalid system bareland bin path".into()))?;
        let launcher_dir = self
            .bareland_vt3_bin
            .parent()
            .ok_or_else(|| Error("invalid bareland-vt3 bin path".into()))?;
        let contents = self.bareland_vt3_unit_contents();
        let launcher_contents = self.bareland_vt3_script_contents();
        let has_kmscon = self.unit_installed(KMSCON_TEMPLATE_UNIT);

        if !self.allow_sudo {
            fs::create_dir_all(bin_dir)
                .map_err(|err| Error(format!("failed to create {}: {err}", bin_dir.display())))?;
            fs::copy(&self.bareland_bin, &self.system_bareland_bin).map_err(|err| {
                Error(format!(
                    "failed to copy {} to {}: {err}",
                    self.bareland_bin.display(),
                    self.system_bareland_bin.display()
                ))
            })?;
            write_file_direct(launcher_dir, &self.bareland_vt3_bin, &launcher_contents).map_err(
                |err| {
                    Error(format!(
                        "failed to write {}: {err}",
                        self.bareland_vt3_bin.display()
                    ))
                },
            )?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ =
                    fs::set_permissions(&self.bareland_vt3_bin, fs::Permissions::from_mode(0o755));
            }
            write_file_direct(unit_dir, &unit_path, &contents)
                .map_err(|err| Error(format!("failed to write {}: {err}", unit_path.display())))?;
            if has_kmscon {
                let _ = self.run_systemctl(&["disable", "--now", KMSCON_TTY3_UNIT]);
                self.run_systemctl(&["mask", KMSCON_TTY3_UNIT])?;
            }
            self.daemon_reload()?;
            self.run_systemctl(&["enable", BARELAND_VT3_UNIT])?;
            return self.run_systemctl(&["restart", BARELAND_VT3_UNIT]);
        }

        // Install bareland and its on-demand standby launcher into /usr/local/bin with clean
        // bin_t SELinux context so systemd (init_t) can execute them without 203/EXEC denials.
        let mask_clause = if has_kmscon {
            "(\"$4\" disable --now kmsconvt@tty3.service >/dev/null 2>&1 || true) && \"$4\" mask kmsconvt@tty3.service && "
        } else {
            ""
        };
        let script = format!(
            "set -eu; umask 022; mkdir -p -- \"$1\" \"$5\" \"$8\"; \
install -m 0755 -- \"$6\" \"$7\"; \
tmp_l=$(mktemp \"$9.XXXXXX\"); printf '%s' \"${{10}}\" > \"$tmp_l\"; chmod 0755 \"$tmp_l\"; mv -- \"$tmp_l\" \"$9\"; \
(command -v restorecon >/dev/null 2>&1 && restorecon -F -- \"$7\" \"$9\" || true); \
tmp=$(mktemp \"$2.XXXXXX\"); printf '%s' \"$3\" > \"$tmp\"; chmod 0644 \"$tmp\"; mv -- \"$tmp\" \"$2\"; \
{mask_clause}\"$4\" daemon-reload && \"$4\" enable bareland-vt3.service && \"$4\" restart bareland-vt3.service"
        );
        let status = Command::new("sudo")
            .args(["--", "sh", "-c", &script, "_"])
            .arg(unit_dir)
            .arg(&unit_path)
            .arg(&contents)
            .arg(&self.systemctl_bin)
            .arg(bin_dir)
            .arg(&self.bareland_bin)
            .arg(&self.system_bareland_bin)
            .arg(launcher_dir)
            .arg(&self.bareland_vt3_bin)
            .arg(&launcher_contents)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| Error(format!("failed to configure vt3 bareland via sudo: {err}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }

    fn apply_vt10_gamescope(&self) -> Result<()> {
        let unit_path = self.gamescope_vt10_unit_path();
        let unit_dir = unit_path
            .parent()
            .ok_or_else(|| Error(format!("invalid unit path: {}", unit_path.display())))?;
        let launcher_dir = self
            .gamescope_vt10_bin
            .parent()
            .ok_or_else(|| Error("invalid gamescope-vt10 bin path".into()))?;
        let select_dir = self
            .steamos_session_select_bin
            .parent()
            .ok_or_else(|| Error("invalid steamos-session-select bin path".into()))?;
        let unit_contents = self.gamescope_vt10_unit_contents();
        let launcher_contents = self.gamescope_vt10_script_contents();
        let select_contents = self.steamos_session_select_contents();
        let has_kmscon = self.unit_installed(KMSCON_TEMPLATE_UNIT);

        if !self.allow_sudo {
            write_file_direct(launcher_dir, &self.gamescope_vt10_bin, &launcher_contents).map_err(
                |err| {
                    Error(format!(
                        "failed to write {}: {err}",
                        self.gamescope_vt10_bin.display()
                    ))
                },
            )?;
            write_file_direct(
                select_dir,
                &self.steamos_session_select_bin,
                &select_contents,
            )
            .map_err(|err| {
                Error(format!(
                    "failed to write {}: {err}",
                    self.steamos_session_select_bin.display()
                ))
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(
                    &self.gamescope_vt10_bin,
                    fs::Permissions::from_mode(0o755),
                );
                let _ = fs::set_permissions(
                    &self.steamos_session_select_bin,
                    fs::Permissions::from_mode(0o755),
                );
            }
            write_file_direct(unit_dir, &unit_path, &unit_contents)
                .map_err(|err| Error(format!("failed to write {}: {err}", unit_path.display())))?;
            if has_kmscon {
                let _ = self.run_systemctl(&["disable", "--now", KMSCON_TTY10_UNIT]);
                self.run_systemctl(&["mask", KMSCON_TTY10_UNIT])?;
            }
            self.daemon_reload()?;
            self.run_systemctl(&["enable", GAMESCOPE_VT10_UNIT])?;
            return self.run_systemctl(&["restart", GAMESCOPE_VT10_UNIT]);
        }

        let mask_clause = if has_kmscon {
            "(\"$4\" disable --now kmsconvt@tty10.service >/dev/null 2>&1 || true) && \"$4\" mask kmsconvt@tty10.service && "
        } else {
            ""
        };
        let script = format!(
            "set -eu; umask 022; mkdir -p -- \"$1\" \"$5\" \"$8\"; \
tmp_l=$(mktemp \"$6.XXXXXX\"); printf '%s' \"$7\" > \"$tmp_l\"; chmod 0755 \"$tmp_l\"; mv -- \"$tmp_l\" \"$6\"; \
tmp_s=$(mktemp \"$9.XXXXXX\"); printf '%s' \"${{10}}\" > \"$tmp_s\"; chmod 0755 \"$tmp_s\"; mv -- \"$tmp_s\" \"$9\"; \
(command -v restorecon >/dev/null 2>&1 && restorecon -F -- \"$6\" \"$9\" || true); \
tmp_u=$(mktemp \"$2.XXXXXX\"); printf '%s' \"$3\" > \"$tmp_u\"; chmod 0644 \"$tmp_u\"; mv -- \"$tmp_u\" \"$2\"; \
{mask_clause}\"$4\" daemon-reload && \"$4\" enable gamescope-vt10.service && \"$4\" restart gamescope-vt10.service"
        );
        let status = Command::new("sudo")
            .args(["--", "sh", "-c", &script, "_"])
            .arg(unit_dir)
            .arg(&unit_path)
            .arg(&unit_contents)
            .arg(&self.systemctl_bin)
            .arg(launcher_dir)
            .arg(&self.gamescope_vt10_bin)
            .arg(&launcher_contents)
            .arg(select_dir)
            .arg(&self.steamos_session_select_bin)
            .arg(&select_contents)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| {
                Error(format!(
                    "failed to configure vt10 gamescope via sudo: {err}"
                ))
            })?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }

    fn apply_vt_placeholders(&self) -> Result<()> {
        let has_kmscon = self.unit_installed(KMSCON_TEMPLATE_UNIT);
        let mut files: Vec<(PathBuf, String)> = Vec::new();
        for &(vt, _, _, _) in VT_PLACEHOLDER_SLOTS {
            if vt < 9 && !has_kmscon {
                continue;
            }
            files.push((self.vt_issue_path(vt), vt_placeholder_issue(vt)));
            files.push((
                self.vt_placeholder_dropin(vt),
                self.vt_placeholder_dropin_contents(vt),
            ));
        }

        if !self.allow_sudo {
            for (path, content) in &files {
                let dir = path
                    .parent()
                    .ok_or_else(|| Error(format!("invalid path: {}", path.display())))?;
                write_file_direct(dir, path, content)
                    .map_err(|err| Error(format!("failed to write {}: {err}", path.display())))?;
            }
            return self.daemon_reload();
        }

        let mut script = String::from("set -eu\numask 022\n");
        let mut args: Vec<String> = Vec::new();
        for (idx, (path, content)) in files.iter().enumerate() {
            let dir = path
                .parent()
                .ok_or_else(|| Error(format!("invalid path: {}", path.display())))?;
            let p_idx = idx * 3 + 1;
            let d_idx = idx * 3 + 2;
            let c_idx = idx * 3 + 3;
            args.push(path.to_string_lossy().into_owned());
            args.push(dir.to_string_lossy().into_owned());
            args.push(content.clone());
            script.push_str(&format!(
                "mkdir -p -- \"${{{d_idx}}}\" && tmp=$(mktemp \"${{{p_idx}}}.XXXXXX\") && printf '%s' \"${{{c_idx}}}\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"${{{p_idx}}}\"\n"
            ));
        }
        let sc_idx = files.len() * 3 + 1;
        args.push(self.systemctl_bin.to_string_lossy().into_owned());
        script.push_str(&format!("\"${{{sc_idx}}}\" daemon-reload\n"));
        // Restart already-active placeholder consoles so updated banners appear immediately.
        for &(vt, _, _, _) in VT_PLACEHOLDER_SLOTS {
            let unit = if vt == 9 {
                format!("getty@tty{vt}.service")
            } else if has_kmscon {
                format!("kmsconvt@tty{vt}.service")
            } else {
                continue;
            };
            script.push_str(&format!(
                "\"${{{sc_idx}}}\" try-restart {unit} >/dev/null 2>&1 || true\n"
            ));
        }

        let mut cmd = Command::new("sudo");
        cmd.args(["--", "sh", "-c", &script, "_"]);
        for arg in &args {
            cmd.arg(arg);
        }
        let status = cmd
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| Error(format!("failed to install vt placeholders via sudo: {err}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }

    fn show_property(&self, unit: Option<&str>, property: &str) -> Result<Option<String>> {
        let mut cmd = Command::new(&self.systemctl_bin);
        cmd.arg("show");
        if let Some(u) = unit {
            cmd.arg(u);
        }
        cmd.arg(format!("--property={property}")).arg("--value");
        let output = cmd
            .output()
            .map_err(|err| Error(format!("failed to run systemctl: {err}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            if stderr.is_empty() {
                return Err(Error(format!(
                    "systemctl show exited with {}",
                    output.status
                )));
            }
            return Err(Error(stderr));
        }
        let val = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if val.is_empty() {
            Ok(None)
        } else {
            Ok(Some(val))
        }
    }

    fn write_dropin_and_reload(&self, path: &Path, contents: &str) -> Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| Error(format!("invalid drop-in path: {}", path.display())))?;

        match write_file_direct(dir, path, contents) {
            Ok(()) => self.daemon_reload(),
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.write_and_reload_with_sudo(dir, path, contents)
            }
            Err(err) => Err(Error(format!("failed to write {}: {err}", path.display()))),
        }
    }

    fn write_dropin_reload_and_action(
        &self,
        path: &Path,
        contents: &str,
        action: &str,
        unit: &str,
    ) -> Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| Error(format!("invalid drop-in path: {}", path.display())))?;

        match write_file_direct(dir, path, contents) {
            Ok(()) => {
                self.daemon_reload()?;
                self.run_systemctl(&[action, unit])
            }
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.write_reload_and_action_with_sudo(dir, path, contents, action, unit)
            }
            Err(err) => Err(Error(format!("failed to write {}: {err}", path.display()))),
        }
    }

    fn remove_dropin_and_reload(&self, path: &Path) -> Result<()> {
        match fs::remove_file(path) {
            Ok(()) => self.daemon_reload(),
            Err(err) if err.kind() == ErrorKind::NotFound => self.daemon_reload(),
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.remove_and_reload_with_sudo(path)
            }
            Err(err) => Err(Error(format!("failed to remove {}: {err}", path.display()))),
        }
    }

    fn remove_dropin_reload_and_try_restart(&self, path: &Path, unit: &str) -> Result<()> {
        match fs::remove_file(path) {
            Ok(()) => {
                self.daemon_reload()?;
                self.run_systemctl(&["try-restart", unit])
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                self.daemon_reload()?;
                self.run_systemctl(&["try-restart", unit])
            }
            Err(err) if err.kind() == ErrorKind::PermissionDenied && self.allow_sudo => {
                self.remove_reload_and_try_restart_with_sudo(path, unit)
            }
            Err(err) => Err(Error(format!("failed to remove {}: {err}", path.display()))),
        }
    }

    fn daemon_reload(&self) -> Result<()> {
        let output = Command::new(&self.systemctl_bin)
            .arg("daemon-reload")
            .output()
            .map_err(|err| Error(format!("failed to run systemctl daemon-reload: {err}")))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if self.allow_sudo && looks_like_permission_error(&stderr) {
            let status = Command::new("sudo")
                .arg("--")
                .arg(&self.systemctl_bin)
                .arg("daemon-reload")
                .stdin(Stdio::inherit())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .status()
                .map_err(|err| Error(format!("failed to run sudo systemctl: {err}")))?;
            if status.success() {
                return Ok(());
            }
            return Err(Error(format!(
                "sudo systemctl daemon-reload exited with {status}"
            )));
        }
        if stderr.is_empty() {
            Err(Error(format!(
                "systemctl daemon-reload exited with {}",
                output.status
            )))
        } else {
            Err(Error(stderr))
        }
    }

    fn write_and_reload_with_sudo(&self, dir: &Path, path: &Path, contents: &str) -> Result<()> {
        let status = Command::new("sudo")
            .args([
                "--",
                "sh",
                "-c",
                "umask 022 && mkdir -p -- \"$1\" && tmp=$(mktemp \"$2.XXXXXX\") && printf '%s' \"$3\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$2\" && \"$4\" daemon-reload",
                "_",
            ])
            .arg(dir)
            .arg(path)
            .arg(contents)
            .arg(&self.systemctl_bin)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error("sudo command not found (run as root to update systemd config)".into())
                } else {
                    Error(format!("failed to run sudo: {err}"))
                }
            })?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }

    fn remove_and_reload_with_sudo(&self, path: &Path) -> Result<()> {
        let status = Command::new("sudo")
            .args([
                "--",
                "sh",
                "-c",
                "rm -f -- \"$1\" && \"$2\" daemon-reload",
                "_",
            ])
            .arg(path)
            .arg(&self.systemctl_bin)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| Error(format!("failed to run sudo: {err}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }

    fn write_reload_and_action_with_sudo(
        &self,
        dir: &Path,
        path: &Path,
        contents: &str,
        action: &str,
        unit: &str,
    ) -> Result<()> {
        let status = Command::new("sudo")
            .args([
                "--",
                "sh",
                "-c",
                "umask 022 && mkdir -p -- \"$1\" && tmp=$(mktemp \"$2.XXXXXX\") && printf '%s' \"$3\" > \"$tmp\" && chmod 0644 \"$tmp\" && mv -- \"$tmp\" \"$2\" && \"$4\" daemon-reload && \"$4\" \"$5\" -- \"$6\"",
                "_",
            ])
            .arg(dir)
            .arg(path)
            .arg(contents)
            .arg(&self.systemctl_bin)
            .arg(action)
            .arg(unit)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| {
                if err.kind() == ErrorKind::NotFound {
                    Error("sudo command not found (run as root to update systemd config)".into())
                } else {
                    Error(format!("failed to run sudo: {err}"))
                }
            })?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }

    fn remove_reload_and_try_restart_with_sudo(&self, path: &Path, unit: &str) -> Result<()> {
        let status = Command::new("sudo")
            .args([
                "--",
                "sh",
                "-c",
                "rm -f -- \"$1\" && \"$2\" daemon-reload && \"$2\" try-restart -- \"$3\"",
                "_",
            ])
            .arg(path)
            .arg(&self.systemctl_bin)
            .arg(unit)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status()
            .map_err(|err| Error(format!("failed to run sudo: {err}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(Error(format!("sudo exited with {status}")))
        }
    }
}

impl Prefs for Systemd {
    fn skip_reason(&self, schema: &str, key: &str) -> Option<String> {
        if schema != SYSTEMD_SCHEMA {
            return None;
        }
        if !self.is_installed() {
            return Some("systemd not installed".into());
        }
        if key == "modemsquasher" && !self.modemsquasher_source().is_file() {
            return Some("modemsquasher not installed".into());
        }
        if key == "bestlinkd-shaper" && !self.bestlinkd_source().is_file() {
            return Some("bestlinkd not installed".into());
        }
        if matches!(key, "modemmanager-fast-stop" | "modemsquasher")
            && !self.unit_installed(MODEMMANAGER_UNIT)
        {
            return Some("ModemManager not installed".into());
        }
        if key == "irqbalance-ban-ioapic-level" && !self.unit_installed(IRQBALANCE_UNIT) {
            return Some("irqbalance.service not installed".into());
        }
        if key == "fprintd-no-timeout" && !self.unit_installed(FPRINTD_UNIT) {
            return Some("fprintd.service not installed".into());
        }
        if key == "vt2-gnome-no-kmscon" && !self.unit_installed(KMSCON_TEMPLATE_UNIT) {
            return Some("kmsconvt@.service not installed".into());
        }
        if key == "vt9-raw-getty" && !self.unit_installed(GETTY_TEMPLATE_UNIT) {
            return Some("getty@.service not installed".into());
        }
        if key == "vt3-bareland" && !self.bareland_bin.is_file() {
            return Some("bareland not installed".into());
        }
        if key == "vt10-gamescope" {
            if !self.gamescope_bin.is_file() {
                return Some("gamescope not installed".into());
            }
            if !self.steam_bin.is_file() {
                return Some("steam not installed".into());
            }
        }
        if key == "vt-placeholders" && !self.unit_installed(GETTY_TEMPLATE_UNIT) {
            return Some("getty@.service not installed".into());
        }
        if key == "zram-zstd" && !self.zram_generator_bin.exists() {
            return Some("zram-generator not installed".into());
        }
        if key == "nvme-emergency-swap" {
            return self.emergency_swap_skip_reason();
        }
        if key == "thp-defrag-defer" && !self.thp_defrag_sysfs.is_file() {
            return Some("transparent_hugepage/defrag not available".into());
        }
        if key == "disable-localsearch"
            && self.installed_localsearch_units().is_empty()
            && !self.tracker3_cache_dir().exists()
        {
            return Some("LocalSearch/Tracker3 user services not installed".into());
        }
        if key == "efi-pstore-enable" {
            if !self.efi_pstore_param.exists() {
                return Some("efi_pstore kernel parameter not available".into());
            }
            if !self.kernel_cmdline_file.is_file() {
                return Some("/etc/kernel/cmdline not found".into());
            }
            if !binary_exists(&self.grubby_bin, "--help") {
                return Some("grubby not installed".into());
            }
        }
        if key == "gdm-no-suspend" {
            if !self.dconf_db_dir.join("gdm.d").is_dir() {
                return Some("GDM dconf directory not found".into());
            }
            if !binary_exists(&self.dconf_bin, "help") {
                return Some("dconf not installed".into());
            }
        }
        None
    }

    fn read(&self, schema: &str, key: &str) -> Result<Option<Value>> {
        if schema != SYSTEMD_SCHEMA {
            return Err(Error(format!("unsupported systemd schema: {schema}")));
        }
        match key {
            "default-timeout-stop" => Ok(self
                .show_property(None, "DefaultTimeoutStopUSec")?
                .map(|v| Value::Str(Cow::Owned(v)))),
            "reboot-watchdog" => Ok(self
                .show_property(None, "RebootWatchdogUSec")?
                .map(|v| Value::Str(Cow::Owned(v)))),
            "kexec-watchdog" => Ok(self
                .show_property(None, "KExecWatchdogUSec")?
                .map(|v| Value::Str(Cow::Owned(v)))),
            "modemmanager-fast-stop" => {
                let timeout = self.show_property(Some(MODEMMANAGER_UNIT), "TimeoutStopUSec")?;
                let mode = self.show_property(Some(MODEMMANAGER_UNIT), "TimeoutStopFailureMode")?;
                let active = timeout.as_deref() == Some(MODEMMANAGER_TIMEOUT)
                    && mode.as_deref() == Some(MODEMMANAGER_FAILURE_MODE);
                Ok(Some(Value::Bool(active)))
            }
            "irqbalance-ban-ioapic-level" => {
                let file_ok = read_optional_file(&self.irqbalance_dropin())?
                    == self.irqbalance_dropin_contents();
                let exec_start = self
                    .show_property(Some(IRQBALANCE_UNIT), "ExecStart")?
                    .unwrap_or_default();
                let unit_ok = IRQBALANCE_BANNED_MODULES
                    .iter()
                    .all(|m| exec_start.contains(&format!("--banmod={m}")));
                Ok(Some(Value::Bool(file_ok && unit_ok)))
            }
            "fprintd-no-timeout" => {
                let file_ok =
                    read_optional_file(&self.fprintd_dropin())? == self.fprintd_dropin_contents();
                let exec_start = self
                    .show_property(Some(FPRINTD_UNIT), "ExecStart")?
                    .unwrap_or_default();
                let unit_ok = exec_start.contains("--no-timeout");
                Ok(Some(Value::Bool(file_ok && unit_ok)))
            }
            "vt2-gnome-no-kmscon" => Ok(Some(Value::Bool(self.is_unit_masked(KMSCON_TTY2_UNIT)))),
            "vt9-raw-getty" => {
                let getty_enabled =
                    self.is_enabled_state(GETTY_TTY9_UNIT).as_deref() == Some("enabled");
                let kmscon_clear = !self.unit_installed(KMSCON_TEMPLATE_UNIT)
                    || self.is_unit_masked(KMSCON_TTY9_UNIT);
                Ok(Some(Value::Bool(getty_enabled && kmscon_clear)))
            }
            "modemsquasher" => Ok(Some(Value::Bool(self.modemsquasher_ready()?))),
            "bestlinkd-shaper" => Ok(Some(Value::Bool(self.bestlinkd_shaper_ready()?))),
            "vt3-bareland" => {
                let unit_path = self.bareland_vt3_unit_path();
                let expected = self.bareland_vt3_unit_contents();
                let file_matches = read_optional_file(&unit_path)? == expected;
                let launcher_ok = read_optional_file(&self.bareland_vt3_bin)?
                    == self.bareland_vt3_script_contents();
                let bin_synced = files_equal(&self.bareland_bin, &self.system_bareland_bin);
                let enabled =
                    self.is_enabled_state(BARELAND_VT3_UNIT).as_deref() == Some("enabled");
                let kmscon_clear = !self.unit_installed(KMSCON_TEMPLATE_UNIT)
                    || self.is_unit_masked(KMSCON_TTY3_UNIT);
                Ok(Some(Value::Bool(
                    file_matches && launcher_ok && bin_synced && enabled && kmscon_clear,
                )))
            }
            "vt10-gamescope" => {
                let unit_ok = read_optional_file(&self.gamescope_vt10_unit_path())?
                    == self.gamescope_vt10_unit_contents();
                let launcher_ok = read_optional_file(&self.gamescope_vt10_bin)?
                    == self.gamescope_vt10_script_contents();
                let select_ok = read_optional_file(&self.steamos_session_select_bin)?
                    == self.steamos_session_select_contents();
                let enabled =
                    self.is_enabled_state(GAMESCOPE_VT10_UNIT).as_deref() == Some("enabled");
                let kmscon_clear = !self.unit_installed(KMSCON_TEMPLATE_UNIT)
                    || self.is_unit_masked(KMSCON_TTY10_UNIT);
                Ok(Some(Value::Bool(
                    unit_ok && launcher_ok && select_ok && enabled && kmscon_clear,
                )))
            }
            "vt-placeholders" => {
                let has_kmscon = self.unit_installed(KMSCON_TEMPLATE_UNIT);
                let mut all_ok = true;
                for &(vt, _, _, _) in VT_PLACEHOLDER_SLOTS {
                    if vt < 9 && !has_kmscon {
                        continue;
                    }
                    let issue_ok =
                        read_optional_file(&self.vt_issue_path(vt))? == vt_placeholder_issue(vt);
                    let dropin_ok = read_optional_file(&self.vt_placeholder_dropin(vt))?
                        == self.vt_placeholder_dropin_contents(vt);
                    if !issue_ok || !dropin_ok {
                        all_ok = false;
                        break;
                    }
                }
                Ok(Some(Value::Bool(all_ok)))
            }
            "zram-zstd" => Ok(Some(Value::Bool(
                read_optional_file(&self.zram_generator_conf())?
                    == self.zram_generator_conf_contents(),
            ))),
            "nvme-emergency-swap" => Ok(Some(Value::Bool(self.emergency_swap_ready()?))),
            "desktop-input-priority" => {
                let mut all_ok = true;
                for &(dir, body) in DESKTOP_INPUT_PRIORITY_DROPINS {
                    let dropin_ok = read_optional_file(&self.desktop_input_priority_dropin(dir))?
                        == self.desktop_input_priority_contents(body);
                    if !dropin_ok {
                        all_ok = false;
                        break;
                    }
                }
                if all_ok {
                    for &name in STALE_USER_SLICE_CONTROL_FILES {
                        if self.stale_user_slice_control_file(name).exists() {
                            all_ok = false;
                            break;
                        }
                    }
                }
                if all_ok && self.uresourced_conf.exists() {
                    let contents = read_optional_file(&self.uresourced_conf)?;
                    all_ok = uresourced_conf_ok(&contents);
                }
                Ok(Some(Value::Bool(all_ok)))
            }
            "thp-defrag-defer" => {
                let sysfs_raw = read_optional_file(&self.thp_defrag_sysfs)?;
                let live_ok = parse_thp_defrag_active(&sysfs_raw).as_deref() == Some("defer");
                let conf_ok = read_optional_file(&self.thp_defrag_tmpfiles_path())?
                    == self.thp_defrag_tmpfiles_contents();
                Ok(Some(Value::Bool(live_ok && conf_ok)))
            }
            "disable-localsearch" => {
                let units = self.installed_localsearch_units();
                let units_ok = units
                    .iter()
                    .all(|unit| self.user_unit_is_masked(unit) && !self.user_unit_is_active(unit));
                let cache_gone = !self.tracker3_cache_dir().exists();
                Ok(Some(Value::Bool(units_ok && cache_gone)))
            }
            "efi-pstore-enable" => {
                let raw = fs::read_to_string(&self.kernel_cmdline_file).map_err(|err| {
                    Error(format!(
                        "failed to read {}: {err}",
                        self.kernel_cmdline_file.display()
                    ))
                })?;
                Ok(Some(Value::Bool(cmdline_has_arg(
                    &raw,
                    EFI_PSTORE_CMDLINE_ARG,
                ))))
            }
            "gdm-no-suspend" => Ok(Some(Value::Bool(self.gdm_dconf_is_current()?))),
            other => Err(Error(format!("unsupported systemd key: {other}"))),
        }
    }

    fn write(&mut self, schema: &str, key: &str, value: &Value) -> Result<()> {
        if schema != SYSTEMD_SCHEMA {
            return Err(Error(format!("unsupported systemd schema: {schema}")));
        }
        match (key, value) {
            ("default-timeout-stop" | "reboot-watchdog" | "kexec-watchdog", Value::Str(dur)) => {
                validate_duration(dur)?;
                let ini_key = match key {
                    "default-timeout-stop" => "DefaultTimeoutStopSec",
                    "reboot-watchdog" => "RebootWatchdogSec",
                    "kexec-watchdog" => "KExecWatchdogSec",
                    _ => unreachable!(),
                };
                let path = self.system_conf_dropin();
                let existing = read_optional_file(&path)?;
                let updated = upsert_ini_key(&existing, "Manager", ini_key, dur);
                self.write_dropin_and_reload(&path, &updated)?;
            }
            ("modemmanager-fast-stop", Value::Bool(true)) => {
                let path = self.modemmanager_dropin();
                let contents = format!(
                    "{CONF_HEADER}\n[Service]\nTimeoutStopSec={MODEMMANAGER_TIMEOUT}\nTimeoutStopFailureMode={MODEMMANAGER_FAILURE_MODE}\n"
                );
                self.write_dropin_and_reload(&path, &contents)?;
            }
            ("modemmanager-fast-stop", Value::Bool(false)) => {
                let path = self.modemmanager_dropin();
                self.remove_dropin_and_reload(&path)?;
            }
            ("irqbalance-ban-ioapic-level", Value::Bool(true)) => {
                let path = self.irqbalance_dropin();
                let contents = self.irqbalance_dropin_contents();
                self.write_dropin_reload_and_action(
                    &path,
                    &contents,
                    "try-restart",
                    IRQBALANCE_UNIT,
                )?;
            }
            ("irqbalance-ban-ioapic-level", Value::Bool(false)) => {
                let path = self.irqbalance_dropin();
                self.remove_dropin_reload_and_try_restart(&path, IRQBALANCE_UNIT)?;
            }
            ("fprintd-no-timeout", Value::Bool(true)) => {
                let path = self.fprintd_dropin();
                let contents = self.fprintd_dropin_contents();
                self.write_dropin_reload_and_action(&path, &contents, "restart", FPRINTD_UNIT)?;
            }
            ("fprintd-no-timeout", Value::Bool(false)) => {
                let path = self.fprintd_dropin();
                self.remove_dropin_reload_and_try_restart(&path, FPRINTD_UNIT)?;
            }
            ("vt2-gnome-no-kmscon", Value::Bool(true)) => {
                self.apply_vt2_gnome_no_kmscon()?;
            }
            ("vt9-raw-getty", Value::Bool(true)) => {
                self.apply_vt9_raw_getty()?;
            }
            ("modemsquasher", Value::Bool(true)) => self.install_modemsquasher()?,
            ("bestlinkd-shaper", Value::Bool(true)) => self.apply_bestlinkd_shaper()?,
            ("vt3-bareland", Value::Bool(true)) => {
                self.apply_vt3_bareland()?;
            }
            ("vt10-gamescope", Value::Bool(true)) => {
                self.apply_vt10_gamescope()?;
            }
            ("vt-placeholders", Value::Bool(true)) => {
                self.apply_vt_placeholders()?;
            }
            ("zram-zstd", Value::Bool(true)) => {
                self.write_dropin_and_reload(
                    &self.zram_generator_conf(),
                    &self.zram_generator_conf_contents(),
                )?;
            }
            ("zram-zstd", Value::Bool(false)) => {
                self.remove_dropin_and_reload(&self.zram_generator_conf())?;
            }
            ("nvme-emergency-swap", Value::Bool(true)) => {
                self.apply_emergency_swap()?;
            }
            ("nvme-emergency-swap", Value::Bool(false)) => {
                self.remove_emergency_swap()?;
            }
            ("desktop-input-priority", Value::Bool(true)) => {
                for &(dir, body) in DESKTOP_INPUT_PRIORITY_DROPINS {
                    let path = self.desktop_input_priority_dropin(dir);
                    let expected = self.desktop_input_priority_contents(body);
                    if read_optional_file(&path)? != expected {
                        self.write_dropin_and_reload(&path, &expected)?;
                    }
                }
                let mut removed_stale = false;
                for &name in STALE_USER_SLICE_CONTROL_FILES {
                    let path = self.stale_user_slice_control_file(name);
                    if path.exists() {
                        self.remove_dropin_and_reload(&path)?;
                        removed_stale = true;
                    }
                }
                if self.uresourced_conf.exists() {
                    let existing = read_optional_file(&self.uresourced_conf)?;
                    if !uresourced_conf_ok(&existing) {
                        let updated = apply_uresourced_conf(&existing);
                        self.write_dropin_reload_and_action(
                            &self.uresourced_conf,
                            &updated,
                            "restart",
                            URESOURCED_UNIT,
                        )?;
                    } else if removed_stale {
                        self.run_systemctl(&["restart", URESOURCED_UNIT])?;
                    }
                }
                self.reload_user_daemon_best_effort();
            }
            ("desktop-input-priority", Value::Bool(false)) => {
                for &(dir, _) in DESKTOP_INPUT_PRIORITY_DROPINS {
                    self.remove_dropin_and_reload(&self.desktop_input_priority_dropin(dir))?;
                }
                self.reload_user_daemon_best_effort();
            }
            ("thp-defrag-defer", Value::Bool(enable)) => {
                self.apply_thp_defrag(*enable)?;
            }
            ("disable-localsearch", Value::Bool(disable)) => {
                self.apply_disable_localsearch(*disable)?;
            }
            ("efi-pstore-enable", Value::Bool(enable)) => {
                self.apply_efi_pstore(*enable)?;
            }
            ("gdm-no-suspend", Value::Bool(enable)) => {
                self.apply_gdm_no_suspend(*enable)?;
            }
            (other, val) => {
                return Err(Error(format!("unsupported systemd write {other} = {val}")));
            }
        }

        match self.read(schema, key)? {
            Some(actual) if actual.satisfies(value) => Ok(()),
            Some(actual) => Err(Error(format!(
                "write did not take effect (read back: {actual})"
            ))),
            None => Err(Error("write did not take effect (value missing)".into())),
        }
    }
}

/// Render a clear VT placeholder login banner for `vt4`..`vt9`.
pub fn vt_placeholder_issue(vt: u8) -> String {
    let (_, _, title, detail) = VT_PLACEHOLDER_SLOTS
        .iter()
        .copied()
        .find(|&(n, _, _, _)| n == vt)
        .unwrap_or((vt, "tty", "Linux Console", ""));

    let map_line1 = format!(
        "  vt2 GNOME  |  vt3 bareland  |  {}  |  {}",
        highlight_slot(vt, 4, "macOS"),
        highlight_slot(vt, 5, "Windows"),
    );
    let map_line2 = format!(
        "  {}  |  {}  |  {}  |  {}  |  vt10 Steam",
        highlight_slot(vt, 6, "telemetry"),
        highlight_slot(vt, 7, "kiosk"),
        highlight_slot(vt, 8, "kmscon"),
        highlight_slot(vt, 9, "raw TTY"),
    );

    format!(
        "\n\
======================================================================\n\
  VT{vt}  |  {title}\n\
  {detail}\n\
----------------------------------------------------------------------\n\
{map_line1}\n\
{map_line2}\n\
  Switch VTs: Ctrl+Left / Ctrl+Right  or  Ctrl+Alt+F1..F10\n\
======================================================================\n\n"
    )
}

fn highlight_slot(active_vt: u8, slot_vt: u8, label: &str) -> String {
    if active_vt == slot_vt {
        format!("[vt{slot_vt} {label}]")
    } else {
        format!("vt{slot_vt} {label}")
    }
}

fn files_equal(a: &Path, b: &Path) -> bool {
    let Ok(ma) = fs::metadata(a) else {
        return false;
    };
    let Ok(mb) = fs::metadata(b) else {
        return false;
    };
    if ma.len() != mb.len() {
        return false;
    }
    match (fs::read(a), fs::read(b)) {
        (Ok(ba), Ok(bb)) => ba == bb,
        _ => false,
    }
}

fn current_uid(home_dir: &Path) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = fs::metadata(home_dir) {
            return meta.uid();
        }
    }
    1000
}

fn write_file_direct(dir: &Path, path: &Path, contents: &str) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(path, contents)
}

fn read_optional_file(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(Error(format!("failed to read {}: {err}", path.display()))),
    }
}

fn validate_duration(s: &str) -> Result<()> {
    if s.is_empty() || s.contains(['\n', '\r', '\0']) || s.chars().any(char::is_whitespace) {
        return Err(Error(format!("invalid systemd duration: {s:?}")));
    }
    Ok(())
}

fn binary_exists(bin: &Path, probe_arg: &str) -> bool {
    match Command::new(bin).arg(probe_arg).output() {
        Ok(_) => true,
        Err(err) if err.kind() == ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

fn looks_like_permission_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("permission denied")
        || lower.contains("access denied")
        || lower.contains("interactive authentication required")
        || lower.contains("not authorized")
}

/// Update `key=value` inside `[section]` of a systemd INI drop-in, preserving comments and
/// other keys/sections.
pub fn upsert_ini_key(existing: &str, section: &str, key: &str, value: &str) -> String {
    let section_header = format!("[{section}]");
    let assignment = format!("{key}={value}");
    if existing.trim().is_empty() {
        return format!("{CONF_HEADER}\n{section_header}\n{assignment}\n");
    }

    let mut out = Vec::new();
    let mut in_section = false;
    let mut section_found = false;
    let mut replaced = false;

    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_section && !replaced {
                out.push(assignment.clone());
                replaced = true;
            }
            in_section = trimmed == section_header;
            if in_section {
                section_found = true;
            }
            out.push(line.to_owned());
            continue;
        }

        if in_section
            && !trimmed.starts_with('#')
            && !trimmed.starts_with(';')
            && trimmed
                .split_once('=')
                .is_some_and(|(k, _)| k.trim() == key)
        {
            if !replaced {
                out.push(assignment.clone());
                replaced = true;
            }
            continue;
        }

        out.push(line.to_owned());
    }

    if !replaced {
        if !section_found {
            out.push(section_header);
        }
        out.push(assignment);
    }

    let mut result = out.join("\n");
    result.push('\n');
    result
}

/// Reads the trimmed value for `key` inside `[section]`, ignoring `#`/`;` comments.
pub fn parse_ini_key(contents: &str, section: &str, key: &str) -> Option<String> {
    let section_header = format!("[{section}]");
    let mut in_section = false;

    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_section = trimmed == section_header;
            continue;
        }
        if !in_section || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim().to_owned());
        }
    }
    None
}

/// Returns true when `contents` contains all `URESOURCED_MEMORY_SETTINGS` values.
pub fn uresourced_conf_ok(contents: &str) -> bool {
    URESOURCED_MEMORY_SETTINGS
        .iter()
        .all(|&(section, key, val)| parse_ini_key(contents, section, key).as_deref() == Some(val))
}

/// Applies all `URESOURCED_MEMORY_SETTINGS` to an existing `uresourced.conf` string.
pub fn apply_uresourced_conf(existing: &str) -> String {
    URESOURCED_MEMORY_SETTINGS
        .iter()
        .fold(existing.to_owned(), |acc, &(section, key, val)| {
            upsert_ini_key(&acc, section, key, val)
        })
}

/// Parses the active choice from `/sys/kernel/mm/transparent_hugepage/defrag`.
pub fn parse_thp_defrag_active(raw: &str) -> Option<String> {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    for tok in &tokens {
        if let Some(inner) = tok.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
            && !inner.is_empty()
        {
            return Some(inner.to_owned());
        }
    }
    if tokens.len() == 1 && !tokens[0].contains(['[', ']']) {
        return Some(tokens[0].to_owned());
    }
    None
}

/// Returns true when `cmdline` contains `arg` as a whitespace-delimited kernel parameter token.
pub fn cmdline_has_arg(cmdline: &str, arg: &str) -> bool {
    cmdline.split_whitespace().any(|tok| tok == arg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upsert_ini_creates_appends_and_updates_keys() {
        let created = upsert_ini_key("", "Manager", "DefaultTimeoutStopSec", "15s");
        assert_eq!(
            created,
            "# Managed by lnxmaster\n[Manager]\nDefaultTimeoutStopSec=15s\n"
        );

        let appended = upsert_ini_key(&created, "Manager", "RebootWatchdogSec", "30s");
        assert_eq!(
            appended,
            "# Managed by lnxmaster\n[Manager]\nDefaultTimeoutStopSec=15s\nRebootWatchdogSec=30s\n"
        );

        let updated = upsert_ini_key(&appended, "Manager", "DefaultTimeoutStopSec", "10s");
        assert_eq!(
            updated,
            "# Managed by lnxmaster\n[Manager]\nDefaultTimeoutStopSec=10s\nRebootWatchdogSec=30s\n"
        );
    }

    #[test]
    fn upsert_ini_inserts_before_following_section() {
        let existing =
            "# Managed by lnxmaster\n[Manager]\nDefaultTimeoutStopSec=15s\n[Other]\nFoo=bar\n";
        let updated = upsert_ini_key(existing, "Manager", "RebootWatchdogSec", "30s");
        assert_eq!(
            updated,
            "# Managed by lnxmaster\n[Manager]\nDefaultTimeoutStopSec=15s\nRebootWatchdogSec=30s\n[Other]\nFoo=bar\n"
        );
    }

    #[test]
    fn uresourced_ini_helpers_parse_apply_and_verify() {
        let fedora_default = "\
[Global]
MaxMemoryMin=10%
#MaxMemoryLow=0

[ActiveUser]
MemoryMin=250M
#MemoryLow=0M
IOWeight=500
CPUWeight=500

[SessionSlice]
#MemoryMin=250M
#MemoryLow=0M

[AppBoost]
ActiveCPUWeight=300
";
        assert_eq!(
            parse_ini_key(fedora_default, "Global", "MaxMemoryMin").as_deref(),
            Some("10%")
        );
        assert_eq!(
            parse_ini_key(fedora_default, "Global", "MaxMemoryLow"),
            None
        );
        assert!(!uresourced_conf_ok(fedora_default));

        let updated = apply_uresourced_conf(fedora_default);
        assert!(uresourced_conf_ok(&updated));
        assert_eq!(
            parse_ini_key(&updated, "Global", "MaxMemoryMin").as_deref(),
            Some("15%")
        );
        assert_eq!(
            parse_ini_key(&updated, "Global", "MaxMemoryLow").as_deref(),
            Some("20%")
        );
        assert_eq!(
            parse_ini_key(&updated, "ActiveUser", "MemoryMin").as_deref(),
            Some("1536M")
        );
        assert_eq!(
            parse_ini_key(&updated, "ActiveUser", "MemoryLow").as_deref(),
            Some("2560M")
        );
        assert_eq!(
            parse_ini_key(&updated, "SessionSlice", "MemoryMin").as_deref(),
            Some("1536M")
        );
        assert_eq!(
            parse_ini_key(&updated, "SessionSlice", "MemoryLow").as_deref(),
            Some("2560M")
        );
        assert_eq!(
            parse_ini_key(&updated, "AppBoost", "ActiveCPUWeight").as_deref(),
            Some("300")
        );
        assert_eq!(apply_uresourced_conf(&updated), updated);
    }

    #[test]
    fn parses_thp_defrag_sysfs_active_token() {
        assert_eq!(
            parse_thp_defrag_active("always defer defer+madvise [madvise] never\n").as_deref(),
            Some("madvise")
        );
        assert_eq!(
            parse_thp_defrag_active("always [defer] defer+madvise madvise never\n").as_deref(),
            Some("defer")
        );
        assert_eq!(parse_thp_defrag_active("defer\n").as_deref(), Some("defer"));
        assert_eq!(parse_thp_defrag_active(""), None);
    }

    #[test]
    fn checks_kernel_cmdline_arg_tokens() {
        let line = "root=UUID=123 ro rhgb quiet efi_pstore.pstore_disable=0\n";
        assert!(cmdline_has_arg(line, "efi_pstore.pstore_disable=0"));
        assert!(!cmdline_has_arg(line, "efi_pstore.pstore_disable=1"));
        assert!(!cmdline_has_arg(line, "efi_pstore.pstore_disable"));
        assert!(!cmdline_has_arg("", "efi_pstore.pstore_disable=0"));
    }
}
