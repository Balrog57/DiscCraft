//! Where DiscCraft keeps the files it needs for a while (M6.1068).

use std::path::PathBuf;

/// The system's temporary folder. On Linux, a folder of this user's in the one that lasts ([`lasting`]), closed to the
/// others: every user of the computer has the same one there, and DiscCraft's folders in it have fixed names, so the
/// second user could write nothing into the first one's.
#[must_use]
pub fn temporary_folder() -> PathBuf {
    #[cfg(target_os = "linux")]
    if let Some(own) = lasting(std::env::var_os("TMPDIR")).and_then(|shared| own_folder(&shared)) {
        return own;
    }
    std::env::temp_dir()
}

/// The folder Linux has for temporary files that may be large and outlive a restart: `TMPDIR`'s (`named`) when it is
/// set, else `/var/tmp`. Many systems keep `/tmp` in memory (`file-hierarchy(7)`): the sound of a long SoundCraft session
/// took as much of the memory as the file is large, and a render of hours was gone with the next start.
#[cfg(target_os = "linux")]
fn lasting(named: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let named = named.map(PathBuf::from).filter(|folder| folder.is_dir());
    named.or_else(|| Some(PathBuf::from("/var/tmp")).filter(|folder| folder.is_dir()))
}

/// `disccraft-<user number>` in `shared`, made when it is not there; `shared` itself when it is this user's. `None` when
/// the folder cannot be made or is somebody else's.
#[cfg(target_os = "linux")]
fn own_folder(shared: &std::path::Path) -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
    // (The system's entry for this program belongs to the user it runs as.)
    let user = std::fs::metadata("/proc/self").ok()?.uid();
    if std::fs::metadata(shared).ok()?.uid() == user {
        return Some(shared.to_path_buf());
    }
    let own = shared.join(format!("disccraft-{user}"));
    // One that is there already is as good, when it is this user's: the check follows no link.
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&own);
    let found = std::fs::symlink_metadata(&own).ok()?;
    (found.is_dir() && found.uid() == user).then_some(own)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{lasting, own_folder};
    use std::os::unix::fs::MetadataExt as _;
    use std::path::Path;

    /// M6.1068: the folder that lasts is used, unless the user names one.
    #[test]
    fn temporary_files_outlive_a_restart() -> Result<(), Box<dyn std::error::Error>> {
        let dir = disccraft_test_support::TempDir::new("lasting")?;
        let named = |folder: &Path| lasting(Some(folder.as_os_str().to_owned()));
        assert_eq!(named(&dir).as_deref(), Some(&*dir));
        if Path::new("/var/tmp").is_dir() {
            assert_eq!(lasting(None).as_deref(), Some(Path::new("/var/tmp")));
            let gone = dir.join("not there");
            assert_eq!(named(&gone).as_deref(), Some(Path::new("/var/tmp")));
        }
        Ok(())
    }

    /// M6.1068: in a folder of everybody's, DiscCraft's files go into one of this user's, closed to the others; a
    /// temporary folder that is the user's own is used as it is.
    #[test]
    fn each_user_has_a_temporary_folder() -> Result<(), Box<dyn std::error::Error>> {
        let dir = disccraft_test_support::TempDir::new("own-temporary")?;
        assert_eq!(own_folder(&dir).as_deref(), Some(&*dir));
        let shared = Path::new("/tmp");
        let user = std::fs::metadata("/proc/self")?.uid();
        if std::fs::metadata(shared)?.uid() == user {
            return Ok(());
        }
        let own = own_folder(shared).ok_or("no folder")?;
        assert_eq!(own, shared.join(format!("disccraft-{user}")));
        assert_eq!(std::fs::metadata(&own)?.mode() & 0o777, 0o700);
        assert_eq!(own_folder(shared), Some(own.clone()), "there already");
        // (Nothing is in it unless DiscCraft runs.)
        let _ = std::fs::remove_dir(&own);
        Ok(())
    }
}
