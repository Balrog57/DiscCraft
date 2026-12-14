//! Whether the system has file dialogs for programs (M6.1067).
//!
//! Windows and macOS always have. On Linux the desktop offers them over the session bus (xdg-desktop-portal's
//! `org.freedesktop.portal.FileChooser`, whose D-Bus documentation gives it a `version` property), and where it does not,
//! the dialogs are shown through the program `zenity`. A small window manager may have neither: every dialog then answers
//! at once as if it had been cancelled.

/// Whether nothing here shows a file dialog. Asks the session bus (a few milliseconds); `false` when that cannot be told.
#[must_use]
pub fn no_file_panel() -> bool {
    #[cfg(target_os = "linux")]
    {
        let places = std::env::var_os("PATH").unwrap_or_default();
        !is_there("zenity", &places) && no_portal()
    }
    #[cfg(not(target_os = "linux"))]
    false
}

/// Whether `program` is in one of the folders `places` lists.
#[cfg(target_os = "linux")]
fn is_there(program: &str, places: &std::ffi::OsStr) -> bool {
    std::env::split_paths(places).any(|place| place.join(program).is_file())
}

/// Whether the session bus says that nobody there offers file dialogs. (Asking starts the portal, as a dialog does.)
#[cfg(target_os = "linux")]
fn no_portal() -> bool {
    let asked = std::process::Command::new("busctl")
        .args(["--user", "--timeout=2", "get-property"])
        .args([
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.FileChooser",
            "version",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    asked.is_ok_and(|status| !status.success())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{is_there, no_file_panel};

    #[test]
    fn a_program_is_looked_for_where_the_path_says() -> Result<(), Box<dyn std::error::Error>> {
        let dir = disccraft_test_support::TempDir::new("file-panel")?;
        let (empty, full) = (dir.join("empty"), dir.join("full"));
        std::fs::create_dir_all(&empty)?;
        std::fs::create_dir_all(full.join("a folder"))?;
        std::fs::write(full.join("zenity"), b"")?;
        assert!(!is_there("zenity", empty.as_os_str()));
        let both = std::env::join_paths([&empty, &full])?;
        assert!(is_there("zenity", &both));
        assert!(!is_there("a folder", &both));
        // Where `zenity` is, a dialog can be shown.
        let places = std::env::var_os("PATH").unwrap_or_default();
        assert!(!(is_there("zenity", &places) && no_file_panel()));
        Ok(())
    }
}
