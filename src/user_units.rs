//! Shared installation for explicitly selected services.
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Command;

pub fn install(dir: &Path, owned: &str, files: &[(String, String)], dry: bool) -> io::Result<bool> {
    let mut changes = Vec::new();
    for (name, data) in files {
        let path = dir.join(name);
        if path.is_symlink() {
            return Err(io::Error::other(format!("Refusing symlink {name}")));
        }
        match fs::read_to_string(&path) {
            Ok(old) if &old == data => continue,
            Ok(old) if !old.starts_with(owned) => {
                return Err(io::Error::other(format!("Unmanaged unit {name}")));
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => changes.push((path, data)),
        }
    }
    for (path, data) in &changes {
        println!("Update {}", path.display());
        if dry {
            continue;
        }
        fs::create_dir_all(dir)?;
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(data.as_bytes())?;
        file.sync_all()?;
        fs::rename(tmp, path)?;
        if fs::read_to_string(path)? != **data {
            return Err(io::Error::other("Unit verification failed"));
        }
    }
    Ok(!changes.is_empty())
}

pub fn control(args: &[&str]) -> io::Result<()> {
    if !Command::new("systemctl")
        .arg("--user")
        .args(args)
        .status()?
        .success()
    {
        return Err(io::Error::other(format!(
            "systemctl --user {args:?} failed"
        )));
    }
    Ok(())
}
