//! How much room a drive has (M6.1064): a build that will not fit is better told before it begins than after three hours.
//!
//! Windows: `GetDiskFreeSpaceExW` (kernel32), what this user may still write, as the Windows API documentation describes
//! it. Linux and macOS: the system's own `df -Pk` (POSIX's output), so that no foreign function is called there.

use std::path::{Path, PathBuf};

/// The bytes that can still be written where `path` is, or will be (the nearest folder of it that is there is asked);
/// `None` when the system does not tell.
#[must_use]
pub fn free_bytes(path: &Path) -> Option<u64> {
    imp::free(&nearest_folder(path)?)
}

/// Whether the two paths are on one drive, as far as can be told (`false` when it cannot).
#[must_use]
pub fn same_drive(one: &Path, other: &Path) -> bool {
    let (Some(one), Some(other)) = (nearest_folder(one), nearest_folder(other)) else {
        return false;
    };
    imp::same(&one, &other)
}

/// The nearest folder on the way up from `path` that is there.
fn nearest_folder(path: &Path) -> Option<PathBuf> {
    let path = std::path::absolute(path).ok()?;
    path.ancestors()
        .find(|folder| folder.is_dir())
        .map(Path::to_path_buf)
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::os::windows::ffi::OsStrExt as _;
    use std::path::{Component, Path};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            folder: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }

    pub(super) fn free(folder: &Path) -> Option<u64> {
        // A share's root is asked with a separator at its end.
        let folder = folder.join("");
        let name: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        let (mut free, mut total, mut total_free) = (0_u64, 0_u64, 0_u64);
        // SAFETY: `name` ends with a zero and lives through the call; the three numbers are valid and writable, and the
        // function keeps no pointer to any of them.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                name.as_ptr(),
                &raw mut free,
                &raw mut total,
                &raw mut total_free,
            )
        };
        (ok != 0).then_some(free)
    }

    pub(super) fn same(one: &Path, other: &Path) -> bool {
        let drive = |path: &Path| match path.components().next() {
            Some(Component::Prefix(prefix)) => {
                Some(prefix.as_os_str().to_string_lossy().to_lowercase())
            }
            _ => None,
        };
        drive(one).is_some_and(|one| Some(one) == drive(other))
    }
}

#[cfg(unix)]
mod imp {
    use std::os::unix::fs::MetadataExt as _;
    use std::path::Path;

    pub(super) fn free(folder: &Path) -> Option<u64> {
        let output = std::process::Command::new("df")
            .arg("-Pk")
            .arg(folder)
            .output()
            .ok()?;
        super::available(&String::from_utf8_lossy(&output.stdout))
    }

    pub(super) fn same(one: &Path, other: &Path) -> bool {
        let drive = |path: &Path| std::fs::metadata(path).ok().map(|found| found.dev());
        drive(one).is_some_and(|one| Some(one) == drive(other))
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    use std::path::Path;

    pub(super) fn free(_folder: &Path) -> Option<u64> {
        None
    }

    pub(super) fn same(_one: &Path, _other: &Path) -> bool {
        false
    }
}

/// The bytes available in the output of `df -Pk` (a line of headings, then: file system, 1024-blocks, used, available,
/// capacity, mounted on).
#[cfg(any(unix, test))]
fn available(df: &str) -> Option<u64> {
    let line = df.lines().nth(1)?;
    // (The name of the file system may hold spaces: counted from the capacity, the number before the first "%".)
    let words: Vec<&str> = line.split_whitespace().collect();
    let capacity = words.iter().position(|word| {
        word.strip_suffix('%')
            .is_some_and(|number| number.parse::<u32>().is_ok())
    })?;
    let kib: u64 = words.get(capacity.checked_sub(1)?)?.parse().ok()?;
    kib.checked_mul(1024)
}

#[cfg(test)]
mod tests {
    use super::{available, free_bytes, same_drive};

    #[test]
    fn a_drive_tells_its_room_for_what_is_not_there_yet() {
        let dir = std::env::temp_dir();
        let new = dir.join("disccraft-not-there").join("BDMV");
        assert!(free_bytes(&dir).is_some_and(|free| free > 0));
        assert!(free_bytes(&new).is_some_and(|free| free > 0));
        assert!(same_drive(&dir, &new));
    }

    #[test]
    fn df_is_read() {
        let df = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n\
                  map auto_home    102400000  98000000   4400000      96% /Users/a b\n";
        assert_eq!(available(df), Some(4_400_000 * 1024));
        assert_eq!(available("df: no such file"), None);
    }
}
