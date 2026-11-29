//! Opening a file in the system's default app for it (M6.578).
//!
//! Windows: `ShellExecuteW` (shell32) with the default verb, as the Windows API documentation describes it. No
//! command shell is involved, so a file name with `&`, `|`, `^` or `%` is only a name (an earlier `cmd /C start`
//! ran what followed a `&` in a name without spaces). Files whose type Windows marks as dangerous (programs,
//! scripts, shortcuts: `AssocIsDangerous`, shlwapi) are refused: DiscCraft opens media, pictures and labels this
//! way, never programs. macOS: `open`. Others: `xdg-open`. Both take the path as one argument, without a shell.

use std::io;
use std::path::Path;

/// Opens `path` in the system's default app for its type.
///
/// # Errors
/// The file's type is one that runs code (a program or script), the path holds a NUL, or the system could not
/// open it (no app for the type, missing file).
pub fn open_with_default_app(path: &Path) -> io::Result<()> {
    if path.as_os_str().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no file to open",
        ));
    }
    imp::open(path)
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::Win32::UI::Shell::{AssocIsDangerous, ShellExecuteW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::PCWSTR;

    /// A NUL-terminated UTF-16 copy of `text`, or `None` when it holds a NUL itself.
    fn wide(text: &std::ffi::OsStr) -> Option<Vec<u16>> {
        let mut units: Vec<u16> = text.encode_wide().collect();
        if units.contains(&0) {
            return None;
        }
        units.push(0);
        Some(units)
    }

    /// Whether Windows marks files with `path`'s extension as running code; a path without an extension is
    /// treated as one (a program can be named without one).
    pub(super) fn dangerous(path: &Path) -> bool {
        let Some(extension) = path.extension() else {
            return true;
        };
        let mut dotted = std::ffi::OsString::from(".");
        dotted.push(extension);
        let Some(extension) = wide(&dotted) else {
            return true;
        };
        // SAFETY: `extension` is a NUL-terminated UTF-16 string that lives across the call; the function only reads
        // it (and the registry).
        unsafe { AssocIsDangerous(PCWSTR(extension.as_ptr())) }.as_bool()
    }

    pub(super) fn open(path: &Path) -> io::Result<()> {
        if dangerous(path) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "{} is a program or script; it is not opened",
                    path.display()
                ),
            ));
        }
        let Some(file) = wide(path.as_os_str()) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the path holds a NUL character",
            ));
        };
        // SAFETY: `file` is a NUL-terminated UTF-16 string that lives across the call; the other strings are null
        // (the default verb, no parameters, the default folder) and there is no owner window. The shell copies what
        // it needs before it returns.
        let result = unsafe {
            ShellExecuteW(
                None,
                PCWSTR::null(),
                PCWSTR(file.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        // The documented result: a value above 32 is success, otherwise one of the SE_ERR_* codes.
        let code = result.0 as isize;
        match code {
            33.. => Ok(()),
            2 | 3 => Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} was not found", path.display()),
            )),
            5 => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("access to {} was denied", path.display()),
            )),
            31 => Err(io::Error::other(format!(
                "no app is set to open {}",
                path.display()
            ))),
            _ => Err(io::Error::other(format!(
                "{} could not be opened (ShellExecute {code})",
                path.display()
            ))),
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::io;
    use std::path::Path;

    pub(super) fn open(path: &Path) -> io::Result<()> {
        // A relative path that starts with `-` would read as an option; DiscCraft passes absolute paths, and a
        // relative one is made explicit.
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            Path::new(".").join(path)
        };
        #[cfg(target_os = "macos")]
        let child = std::process::Command::new("open").arg(&path).spawn();
        #[cfg(not(target_os = "macos"))]
        let child = std::process::Command::new("xdg-open").arg(&path).spawn();
        child.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::open_with_default_app;
    use std::path::Path;

    #[test]
    fn an_empty_path_is_refused() {
        assert!(open_with_default_app(Path::new("")).is_err());
    }

    /// The name that once ran a command through `cmd /C start`: now a program's type is refused before anything
    /// runs, and nothing after the `&` is executed.
    #[cfg(windows)]
    #[test]
    fn programs_and_scripts_are_refused_whatever_their_names() {
        let folder = std::env::temp_dir().join(format!("disccraft-open-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&folder);
        let marker = folder.join("marker.txt");
        for name in [
            "a&echo>marker.txt&.bat",
            "x.cmd",
            "x.exe",
            "x.ps1",
            "x.lnk",
            "noextension",
        ] {
            let path = folder.join(name);
            let error = open_with_default_app(&path).expect_err(name);
            assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied, "{name}");
        }
        assert!(!marker.exists());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[cfg(windows)]
    #[test]
    fn media_and_pictures_are_not_dangerous() {
        for name in ["menu.psd", "label.designcraft", "clip.mp4", "still.png"] {
            assert!(!super::imp::dangerous(Path::new(name)), "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_nul_in_the_path_is_refused() {
        use std::os::windows::ffi::OsStringExt;
        let units: Vec<u16> = "a\0b.png".encode_utf16().collect();
        let path = std::ffi::OsString::from_wide(&units);
        let error = open_with_default_app(Path::new(&path)).expect_err("NUL");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }
}
