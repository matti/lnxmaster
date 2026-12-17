//! Integration tests against the real `gsettings` CLI using an isolated
//! `GSETTINGS_BACKEND=keyfile` directory. Never touches the user's real dconf database.

use lnxmaster::apply::{Mode, Status, apply};
use lnxmaster::prefs::{
    Display, FedoraCodecs, Firefox, Firewall, Flatpak, GSettings, Groups, LocalMail, Modprobe, Pam,
    Prefs, Startup, Sysctl, SystemPrefs, Systemd, Udev, Vconsole, Viewer3d,
};
use lnxmaster::settings::{SETTINGS, SYSCTL_SCHEMA};
use lnxmaster::value::Value;
use std::borrow::Cow;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lnxmaster-test-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn system_backends_round_trip_and_idempotency() {
    let dir = TempDir::new("roundtrip");
    let proc_sys = dir.0.join("proc-sys");
    let sysctl_d = dir.0.join("sysctl.d");
    let inotify_path = proc_sys.join("fs/inotify/max_user_instances");
    fs::create_dir_all(inotify_path.parent().unwrap()).expect("create fake proc dir");
    fs::write(&inotify_path, "128\n").expect("seed fake proc value");
    let sysrq_path = proc_sys.join("kernel/sysrq");
    fs::create_dir_all(sysrq_path.parent().unwrap()).expect("create fake kernel proc dir");
    fs::write(&sysrq_path, "16\n").expect("seed fake sysrq value");
    let panic_oops_path = proc_sys.join("kernel/panic_on_oops");
    fs::write(&panic_oops_path, "0\n").expect("seed fake panic_on_oops value");
    let hardlockup_path = proc_sys.join("kernel/hardlockup_panic");
    fs::write(&hardlockup_path, "0\n").expect("seed fake hardlockup_panic value");
    let panic_path = proc_sys.join("kernel/panic");
    fs::write(&panic_path, "0\n").expect("seed fake panic value");
    let page_cluster_path = proc_sys.join("vm/page-cluster");
    fs::create_dir_all(page_cluster_path.parent().unwrap()).expect("create fake vm proc dir");
    fs::write(&page_cluster_path, "3\n").expect("seed fake page-cluster value");
    let watermark_path = proc_sys.join("vm/watermark_boost_factor");
    fs::write(&watermark_path, "15000\n").expect("seed fake watermark_boost_factor value");
    let watermark_scale_path = proc_sys.join("vm/watermark_scale_factor");
    fs::write(&watermark_scale_path, "10\n").expect("seed fake watermark_scale_factor value");
    let min_free_path = proc_sys.join("vm/min_free_kbytes");
    fs::write(&min_free_path, "67584\n").expect("seed fake min_free_kbytes value");
    let vfs_cache_path = proc_sys.join("vm/vfs_cache_pressure");
    fs::write(&vfs_cache_path, "100\n").expect("seed fake vfs_cache_pressure value");
    let compaction_path = proc_sys.join("vm/compaction_proactiveness");
    fs::write(&compaction_path, "20\n").expect("seed fake compaction_proactiveness value");
    let dirty_bg_path = proc_sys.join("vm/dirty_background_bytes");
    fs::write(&dirty_bg_path, "0\n").expect("seed fake dirty_background_bytes value");
    let dirty_bytes_path = proc_sys.join("vm/dirty_bytes");
    fs::write(&dirty_bytes_path, "0\n").expect("seed fake dirty_bytes value");
    let swappiness_path = proc_sys.join("vm/swappiness");
    fs::write(&swappiness_path, "60\n").expect("seed fake swappiness value");
    let cc_path = proc_sys.join("net/ipv4/tcp_congestion_control");
    fs::create_dir_all(cc_path.parent().unwrap()).expect("create fake net ipv4 proc dir");
    fs::write(&cc_path, "cubic\n").expect("seed fake tcp_congestion_control value");
    let rp_path = proc_sys.join("net/ipv4/conf/default/rp_filter");
    fs::create_dir_all(rp_path.parent().unwrap()).expect("create fake rp_filter proc dir");
    fs::write(&rp_path, "1\n").expect("seed fake rp_filter value");
    let backlog_path = proc_sys.join("net/core/netdev_max_backlog");
    fs::create_dir_all(backlog_path.parent().unwrap()).expect("create fake net core proc dir");
    fs::write(&backlog_path, "1000\n").expect("seed fake netdev_max_backlog value");

    let os_release = dir.0.join("os-release");
    fs::write(&os_release, "ID=ubuntu\nVERSION_ID=\"24.04\"\n").expect("seed fake os-release");

    let mut prefs = SystemPrefs::with_backends(
        GSettings::with_keyfile_dir(&dir.0),
        Sysctl::with_dirs(&proc_sys, &sysctl_d),
        Modprobe::with_dirs(dir.0.join("no-sys-module"), dir.0.join("modprobe.d")),
        Systemd::with_test_env(dir.0.join("systemd"), dir.0.join("no-systemctl")),
        Vconsole::with_test_env(
            dir.0.join("vconsole.conf"),
            vec![dir.0.join("no-consolefonts")],
            dir.0.join("no-systemctl"),
        ),
        Groups::with_test_env(dir.0.join("no-group"), "testuser", dir.0.join("no-usermod")),
        Udev::with_test_env(
            dir.0.join("no-i2c"),
            dir.0.join("udev-rules"),
            dir.0.join("no-udevadm"),
        ),
        Firewall::with_bins(dir.0.join("no-firewall-cmd"), dir.0.join("no-systemctl")),
        Flatpak::with_bin(dir.0.join("no-flatpak")),
        FedoraCodecs::with_test_env(
            &os_release,
            dir.0.join("no-ostree"),
            dir.0.join("no-pci"),
            dir.0.join("no-rpm"),
            dir.0.join("no-dnf"),
        ),
        Startup::with_test_env(
            dir.0.join("autostart"),
            dir.0.join("extensions"),
            vec![dir.0.join("no-apps")],
            Some(dir.0.clone()),
            Some(dir.0.join("no-schemas")),
        ),
        Display::with_bin(dir.0.join("no-gdbus")),
        Pam::with_test_env(
            dir.0.join("no-pam.d"),
            vec![dir.0.join("no-security")],
            dir.0.join("no-echo"),
        ),
        LocalMail::with_test_env(
            &os_release,
            dir.0.join("no-ostree"),
            dir.0.join("no-rpm"),
            dir.0.join("no-dnf"),
            dir.0.join("no-smtpd"),
            dir.0.join("no-systemctl"),
            dir.0.join("smtpd.conf"),
            dir.0.join("aliases"),
            dir.0.join("no-zsh-custom"),
            dir.0.join("Maildir/INBOX"),
            "testuser",
        ),
        Viewer3d::with_test_env(
            &os_release,
            dir.0.join("no-ostree"),
            dir.0.join("no-rpm"),
            dir.0.join("no-dnf"),
            dir.0.join("no-flatpak"),
            dir.0.join("no-xdg-mime"),
            dir.0.join("no-update-desktop-database"),
            dir.0.join("exhibit-wrapper"),
            dir.0.join("applications/io.github.nokse22.Exhibit.desktop"),
            dir.0.join("no-sushi"),
            dir.0.join("sushi-plugins"),
        ),
        Firefox::with_test_env(vec![dir.0.join("no-firefox")], dir.0.join("no-python3")),
    );

    // Dry-run against fresh defaults reports changes without writing.
    let dry = apply(&mut prefs, SETTINGS, Mode::DryRun);
    assert!(!dry.has_failures(), "dry-run failed: {:?}", dry.entries);
    assert!(
        !dir.0.join("glib-2.0/settings/keyfile").exists(),
        "dry-run must not write keyfile"
    );
    assert!(
        !sysctl_d.join("99-lnxmaster.conf").exists(),
        "dry-run must not write sysctl.d conf"
    );
    assert_eq!(fs::read_to_string(&inotify_path).unwrap(), "128\n");

    // Real apply writes settings into the isolated backends and reads them back.
    let first = apply(&mut prefs, SETTINGS, Mode::Apply);
    assert!(!first.has_failures(), "apply failed: {:?}", first.entries);
    assert_eq!(
        prefs
            .read("org.gnome.desktop.peripherals.keyboard", "delay")
            .unwrap(),
        Some(Value::Uint(225))
    );
    assert_eq!(
        prefs
            .read("org.gnome.desktop.peripherals.keyboard", "repeat-interval")
            .unwrap(),
        Some(Value::Uint(25))
    );
    assert_eq!(
        prefs
            .read("org.gnome.desktop.peripherals.keyboard", "repeat")
            .unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        prefs
            .read(
                "org.gnome.desktop.peripherals.touchpad",
                "disable-while-typing"
            )
            .unwrap(),
        Some(Value::Bool(true))
    );
    let dwt_timeout_skipped = first.entries.iter().any(|e| {
        e.setting.schema == "org.gnome.desktop.peripherals.touchpad"
            && e.setting.key == "disable-while-typing-timeout"
            && matches!(e.status, Status::Skipped(_))
    });
    if !dwt_timeout_skipped {
        assert_eq!(
            prefs
                .read(
                    "org.gnome.desktop.peripherals.touchpad",
                    "disable-while-typing-timeout"
                )
                .unwrap(),
            Some(Value::Uint(150))
        );
    }
    assert_eq!(
        prefs
            .read("org.gnome.desktop.sound", "event-sounds")
            .unwrap(),
        Some(Value::Bool(false))
    );
    assert_eq!(
        prefs
            .read(
                "org.gnome.settings-daemon.plugins.media-keys",
                "volume-up-static"
            )
            .unwrap(),
        Some(Value::StrArray(Cow::Borrowed(&[])))
    );
    assert_eq!(
        prefs
            .read(
                "org.gnome.settings-daemon.plugins.media-keys",
                "volume-down-static"
            )
            .unwrap(),
        Some(Value::StrArray(Cow::Borrowed(&[])))
    );
    assert_eq!(
        prefs
            .read(
                "org.gnome.settings-daemon.plugins.media-keys",
                "volume-mute-static"
            )
            .unwrap(),
        Some(Value::StrArray(Cow::Borrowed(&[])))
    );
    assert_eq!(
        prefs
            .read(
                "org.gnome.settings-daemon.plugins.media-keys",
                "volume-up-quiet-static"
            )
            .unwrap(),
        Some(Value::StrArray(Cow::Borrowed(&[
            Cow::Borrowed("XF86AudioRaiseVolume"),
            Cow::Borrowed("<Ctrl>XF86AudioRaiseVolume"),
            Cow::Borrowed("<Alt>XF86AudioRaiseVolume"),
            Cow::Borrowed("<Alt><Ctrl>XF86AudioRaiseVolume"),
        ])))
    );
    assert_eq!(
        prefs
            .read(
                "org.gnome.settings-daemon.plugins.media-keys",
                "volume-down-quiet-static"
            )
            .unwrap(),
        Some(Value::StrArray(Cow::Borrowed(&[
            Cow::Borrowed("XF86AudioLowerVolume"),
            Cow::Borrowed("<Ctrl>XF86AudioLowerVolume"),
            Cow::Borrowed("<Alt>XF86AudioLowerVolume"),
            Cow::Borrowed("<Alt><Ctrl>XF86AudioLowerVolume"),
        ])))
    );
    assert_eq!(
        prefs
            .read(
                "org.gnome.settings-daemon.plugins.media-keys",
                "volume-mute-quiet-static"
            )
            .unwrap(),
        Some(Value::StrArray(Cow::Borrowed(&[
            Cow::Borrowed("XF86AudioMute"),
            Cow::Borrowed("<Alt>XF86AudioMute"),
        ])))
    );
    assert_eq!(
        prefs
            .read(
                "org.gnome.settings-daemon.plugins.power",
                "sleep-inactive-ac-type"
            )
            .unwrap(),
        Some(Value::Str(Cow::Borrowed("nothing")))
    );
    assert_eq!(
        prefs
            .read(
                "org.gnome.settings-daemon.plugins.power",
                "sleep-inactive-battery-type"
            )
            .unwrap(),
        Some(Value::Str(Cow::Borrowed("nothing")))
    );
    let tracker_skipped = first.entries.iter().any(|e| {
        e.setting.schema == "org.freedesktop.Tracker3.Miner.Files"
            && matches!(e.status, Status::Skipped(_))
    });
    if !tracker_skipped {
        assert_eq!(
            prefs
                .read(
                    "org.freedesktop.Tracker3.Miner.Files",
                    "index-recursive-directories"
                )
                .unwrap(),
            Some(Value::StrArray(Cow::Borrowed(&[])))
        );
        assert_eq!(
            prefs
                .read(
                    "org.freedesktop.Tracker3.Miner.Files",
                    "index-single-directories"
                )
                .unwrap(),
            Some(Value::StrArray(Cow::Borrowed(&[])))
        );
        assert_eq!(
            prefs
                .read("org.freedesktop.Tracker3.Miner.Files", "enable-monitors")
                .unwrap(),
            Some(Value::Bool(false))
        );
        assert_eq!(
            prefs
                .read("org.freedesktop.Tracker3.Miner.Files", "crawling-interval")
                .unwrap(),
            Some(Value::Int(-2))
        );
    }
    assert_eq!(
        prefs
            .read(SYSCTL_SCHEMA, "fs.inotify.max_user_instances")
            .unwrap(),
        Some(Value::Uint(1024))
    );
    assert_eq!(
        prefs.read(SYSCTL_SCHEMA, "kernel.sysrq").unwrap(),
        Some(Value::Uint(244))
    );
    assert_eq!(
        prefs.read(SYSCTL_SCHEMA, "kernel.panic_on_oops").unwrap(),
        Some(Value::Uint(1))
    );
    assert_eq!(
        prefs
            .read(SYSCTL_SCHEMA, "kernel.hardlockup_panic")
            .unwrap(),
        Some(Value::Uint(1))
    );
    assert_eq!(
        prefs.read(SYSCTL_SCHEMA, "kernel.panic").unwrap(),
        Some(Value::Uint(10))
    );
    assert_eq!(
        prefs.read(SYSCTL_SCHEMA, "vm.page-cluster").unwrap(),
        Some(Value::Uint(0))
    );
    assert_eq!(
        prefs
            .read(SYSCTL_SCHEMA, "vm.watermark_boost_factor")
            .unwrap(),
        Some(Value::Uint(0))
    );
    assert_eq!(
        prefs
            .read(SYSCTL_SCHEMA, "vm.watermark_scale_factor")
            .unwrap(),
        Some(Value::Uint(100))
    );
    assert_eq!(
        prefs.read(SYSCTL_SCHEMA, "vm.min_free_kbytes").unwrap(),
        Some(Value::Uint(131_072))
    );
    assert_eq!(
        prefs.read(SYSCTL_SCHEMA, "vm.vfs_cache_pressure").unwrap(),
        Some(Value::Uint(200))
    );
    assert_eq!(
        prefs
            .read(SYSCTL_SCHEMA, "vm.compaction_proactiveness")
            .unwrap(),
        Some(Value::Uint(40))
    );
    assert_eq!(
        prefs
            .read(SYSCTL_SCHEMA, "vm.dirty_background_bytes")
            .unwrap(),
        Some(Value::Uint(67_108_864))
    );
    assert_eq!(
        prefs.read(SYSCTL_SCHEMA, "vm.dirty_bytes").unwrap(),
        Some(Value::Uint(268_435_456))
    );
    assert_eq!(
        prefs.read(SYSCTL_SCHEMA, "vm.swappiness").unwrap(),
        Some(Value::Uint(10))
    );
    assert_eq!(
        prefs
            .read(SYSCTL_SCHEMA, "net.ipv4.tcp_congestion_control")
            .unwrap(),
        Some(Value::Str(Cow::Borrowed("bbr")))
    );
    assert_eq!(
        prefs
            .read(SYSCTL_SCHEMA, "net.ipv4.conf.default.rp_filter")
            .unwrap(),
        Some(Value::Uint(2))
    );
    assert_eq!(
        prefs
            .read(SYSCTL_SCHEMA, "net.core.netdev_max_backlog")
            .unwrap(),
        Some(Value::Uint(16384))
    );
    assert_eq!(
        fs::read_to_string(sysctl_d.join("99-lnxmaster.conf")).unwrap(),
        "# Managed by lnxmaster\nfs.inotify.max_user_instances = 1024\nkernel.sysrq = 244\nkernel.panic_on_oops = 1\nkernel.hardlockup_panic = 1\nkernel.panic = 10\nvm.page-cluster = 0\nvm.watermark_boost_factor = 0\nvm.watermark_scale_factor = 100\nvm.min_free_kbytes = 131072\nvm.vfs_cache_pressure = 200\nvm.compaction_proactiveness = 40\nvm.dirty_background_bytes = 67108864\nvm.dirty_bytes = 268435456\nvm.swappiness = 10\nnet.ipv4.tcp_congestion_control = bbr\nnet.ipv4.conf.default.rp_filter = 2\nnet.core.netdev_max_backlog = 16384\n"
    );

    // Running again is a no-op: every applicable entry is unchanged, non-applicable entries stay skipped.
    let second = apply(&mut prefs, SETTINGS, Mode::Apply);
    assert!(!second.has_failures());
    assert!(
        second
            .entries
            .iter()
            .all(|e| matches!(e.status, Status::Unchanged | Status::Skipped(_))),
        "expected all unchanged or skipped, got: {:?}",
        second.entries
    );
}

#[test]
fn unknown_schema_and_key_return_errors() {
    let dir = TempDir::new("errors");
    let prefs = GSettings::with_keyfile_dir(&dir.0);

    assert!(prefs.read("org.lnxmaster.nonexistent", "key").is_err());
    assert!(
        prefs
            .read("org.gnome.desktop.peripherals.keyboard", "nonexistent-key")
            .is_err()
    );
}
