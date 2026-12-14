//! The libraries a window needs on Linux (M6.1091).
//!
//! The window system's libraries are not among those the program is linked to: winit (the window) and wgpu (the drawing)
//! open them by name while DiscCraft starts, and where one was not there the program ended before its window, with a panic
//! that named no package. The packages ask for them (`packaging/linux/package.sh` has the same table); an AppImage and a
//! `.tar.gz` cannot, so DiscCraft looks for them first and says what to install.
//!
//! `dlopen` as POSIX and the Linux manual pages describe it.

use std::ffi::CStr;

/// A library, and the packages it comes in.
#[derive(Debug, PartialEq, Eq)]
struct Library {
    file: &'static CStr,
    /// Debian and Ubuntu.
    debian: &'static str,
    fedora: &'static str,
    arch: &'static str,
}

const fn library(
    file: &'static CStr,
    debian: &'static str,
    fedora: &'static str,
    arch: &'static str,
) -> Library {
    Library {
        file,
        debian,
        fedora,
        arch,
    }
}

/// The keyboard, on either window system.
const KEYBOARD: Library = library(
    c"libxkbcommon.so.0",
    "libxkbcommon0",
    "libxkbcommon",
    "libxkbcommon",
);

/// What a desktop's windows are opened with.
#[derive(Debug, PartialEq, Eq)]
struct WindowSystem {
    /// Without one of these there is no window.
    window: &'static [Library],
    /// The window is drawn through Vulkan, or through these.
    drawing: &'static [Library],
}

const VULKAN: &CStr = c"libvulkan.so.1";
const EGL: Library = library(c"libEGL.so.1", "libegl1", "libglvnd-egl", "libglvnd");

const X11: WindowSystem = WindowSystem {
    window: &[
        library(c"libX11.so.6", "libx11-6", "libX11", "libx11"),
        library(c"libX11-xcb.so.1", "libx11-xcb1", "libX11-xcb", "libx11"),
        library(
            c"libXcursor.so.1",
            "libxcursor1",
            "libXcursor",
            "libxcursor",
        ),
        library(c"libXi.so.6", "libxi6", "libXi", "libxi"),
        library(c"libxcb.so.1", "libxcb1", "libxcb", "libxcb"),
        KEYBOARD,
        library(
            c"libxkbcommon-x11.so.0",
            "libxkbcommon-x11-0",
            "libxkbcommon-x11",
            "libxkbcommon-x11",
        ),
    ],
    drawing: &[EGL],
};

const WAYLAND: WindowSystem = WindowSystem {
    window: &[
        library(
            c"libwayland-client.so.0",
            "libwayland-client0",
            "libwayland-client",
            "wayland",
        ),
        KEYBOARD,
    ],
    drawing: &[
        EGL,
        library(
            c"libwayland-egl.so.1",
            "libwayland-egl1",
            "libwayland-egl",
            "wayland",
        ),
    ],
};

/// The desktop's window system, as its session names it; winit asks the same variables, Wayland first.
fn window_system(variable: impl Fn(&str) -> bool) -> Option<WindowSystem> {
    if variable("WAYLAND_DISPLAY") || variable("WAYLAND_SOCKET") {
        Some(WAYLAND)
    } else {
        // (No desktop at all: winit says so.)
        variable("DISPLAY").then_some(X11)
    }
}

/// What to tell when a library the window needs is not installed, with the packages that bring it; `None` when they are
/// all there.
pub fn missing_for_a_window() -> Option<String> {
    let system =
        window_system(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))?;
    missing(&system, opens)
}

fn missing(system: &WindowSystem, there: impl Fn(&CStr) -> bool) -> Option<String> {
    let drawing = if there(VULKAN) { &[] } else { system.drawing };
    let needed = system.window.iter().chain(drawing);
    message(needed.filter(|library| !there(library.file)))
}

fn message<'a>(missing: impl Iterator<Item = &'a Library>) -> Option<String> {
    let lines: Vec<String> = missing
        .map(|library| {
            let Library {
                debian,
                fedora,
                arch,
                ..
            } = library;
            let file = library.file.to_string_lossy();
            let others = if fedora == arch {
                format!("{fedora} (Fedora, Arch Linux)")
            } else {
                format!("{fedora} (Fedora), {arch} (Arch Linux)")
            };
            format!("{file} is not installed. Its package: {debian} (Debian, Ubuntu), {others}")
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Whether `file` is there. (It stays open: the window opens it again in a moment.)
#[allow(unsafe_code)]
fn opens(file: &CStr) -> bool {
    use std::ffi::{c_char, c_int, c_void};

    /// `RTLD_LAZY` (the same number on every Linux).
    const LAZY: c_int = 1;

    #[link(name = "dl")]
    unsafe extern "C" {
        fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void;
    }

    // SAFETY: `file` is a string that ends in NUL and lives for the call; the libraries of the tables are the desktop's
    // own, which the window is about to open itself.
    let library = unsafe { dlopen(file.as_ptr(), LAZY) };
    !library.is_null()
}

#[cfg(test)]
mod tests {
    use super::{Library, WAYLAND, X11, library, message, missing, opens, window_system};
    use std::ffi::CStr;

    /// M6.1091: a library that is not there is named with its package on each distribution.
    #[test]
    fn a_missing_library_is_named_with_its_package() {
        let none = library(c"libdisccraft-none.so.0", "libnone0", "libnone", "none");
        assert!(!opens(none.file));
        assert!(opens(c"libc.so.6"));
        assert_eq!(message([].iter()), None);
        let same = library(c"libdisccraft-same.so.0", "libsame0", "libsame", "libsame");
        assert_eq!(
            message([&none, &same].into_iter()).unwrap(),
            "libdisccraft-none.so.0 is not installed. Its package: libnone0 (Debian, Ubuntu), libnone (Fedora), none (Arch Linux)\n\
             libdisccraft-same.so.0 is not installed. Its package: libsame0 (Debian, Ubuntu), libsame (Fedora, Arch Linux)"
        );
    }

    /// M6.1091: the libraries of the window system in use are looked for, and those of EGL only without Vulkan.
    #[test]
    fn the_window_system_in_use_is_looked_at() {
        let with = |set: &'static [&str]| window_system(move |name| set.contains(&name));
        assert_eq!(with(&["DISPLAY", "WAYLAND_DISPLAY"]), Some(WAYLAND));
        assert_eq!(with(&["WAYLAND_SOCKET"]), Some(WAYLAND));
        assert_eq!(with(&["DISPLAY"]), Some(X11));
        assert_eq!(with(&[]), None);

        let without = |system, gone: &[&CStr]| {
            let told = missing(&system, |file| !gone.contains(&file)).unwrap_or_default();
            let files = told.lines().filter_map(|line| line.split(' ').next());
            files.map(str::to_owned).collect::<Vec<_>>()
        };
        assert!(without(X11, &[]).is_empty());
        assert!(without(X11, &[c"libwayland-client.so.0"]).is_empty());
        let keyboard = c"libxkbcommon-x11.so.0";
        assert_eq!(without(X11, &[keyboard]), ["libxkbcommon-x11.so.0"]);
        assert!(without(WAYLAND, &[keyboard, c"libX11.so.6"]).is_empty());
        for system in [X11, WAYLAND] {
            assert!(without(system, &[c"libEGL.so.1", c"libwayland-egl.so.1"]).is_empty());
        }
        let no_vulkan = &[c"libvulkan.so.1", c"libwayland-egl.so.1"];
        assert!(without(X11, no_vulkan).is_empty());
        assert_eq!(without(WAYLAND, no_vulkan), ["libwayland-egl.so.1"]);
        assert_eq!(
            without(X11, &[c"libvulkan.so.1", c"libEGL.so.1"]),
            ["libEGL.so.1"]
        );
    }

    /// M6.1091: the packages (`packaging/linux/package.sh`) ask for every library the window needs, by the same names.
    #[test]
    fn the_packages_name_the_same_libraries() {
        let script = include_str!("../../../packaging/linux/package.sh");
        let (_, opened) = script.split_once("\nopened=\"").unwrap();
        let (opened, _) = opened.split_once('"').unwrap();
        for system in [X11, WAYLAND] {
            for Library {
                file, debian, arch, ..
            } in system.window.iter().chain(system.drawing)
            {
                let file = file.to_str().unwrap();
                assert!(opened.split_whitespace().any(|name| name == file), "{file}");
                let line = format!("{file}) library \"$1\" {debian} {arch} ;;");
                assert!(script.contains(&line), "package.sh has no `{line}`");
            }
        }
    }
}
