#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable,
    clippy::indexing_slicing
)]

use disccraft_ui_egui::{
    DiscCraftApp, apply_theme, enable_media_cache, framework, install_crash_log, install_fonts,
};
use std::path::PathBuf;
use std::process::ExitCode;

/// M6.500: mimalloc as the allocator. A transcode asks for pictures of megabytes many times a second; the system's
/// allocator gave each fresh pages (half a million page faults a second), on which several transcodes side by side
/// waited for one another. mimalloc reuses its own pages: five clips at once went 1.8 times as fast.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

struct AppWrapper {
    app: DiscCraftApp,
}

impl AppWrapper {
    fn new(cc: &eframe::CreationContext<'_>, launch: Launch) -> Self {
        // The UI runtime the panels' docking and the menu bar are built on (M9.54), before the fonts, which it notes.
        framework::install(&cc.egui_ctx);
        install_fonts(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx);

        enable_media_cache();
        let mut app = DiscCraftApp::new(&cc.egui_ctx);
        // M9.72: a project double-clicked while this DiscCraft runs comes here instead of to a second window.
        app.serve_later_launches(&cc.egui_ctx);
        // On macOS the menus go to the system's menu bar (nothing happens elsewhere).
        app.install_native_menu(&cc.egui_ctx);

        if let Some(path) = launch.path {
            app.open_or_tell(&path);
        }
        // M6.968: what a DiscCraft that crashed left in the temporary folder.
        app.clean_up_left_files();
        // M9.74: the control channel, only when it was asked for (`--control <PORT>`, with DISCCRAFT_CONTROL_TOKEN).
        if let Some(port) = launch.control
            && let Err(error) = app.start_control(&cc.egui_ctx, port)
        {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "DiscCraft: no control channel: {error}");
        }

        Self { app }
    }
}

impl eframe::App for AppWrapper {
    fn logic(&mut self, ctx: &eframe::egui::Context, _frame: &mut eframe::Frame) {
        // The window's close goes through the UI runtime, which asks whether it may close (unsaved work, a disc being
        // written).
        framework::close_path(ctx, || self.app.close_decision());
        // M6.1000: a minimized window has no `ui`: its job goes on here, and what asks for it brings it back.
        self.app.while_hidden(ctx);
    }

    fn ui(&mut self, ui: &mut eframe::egui::Ui, frame: &mut eframe::Frame) {
        framework::before_ui(ui.ctx(), frame);
        self.app.ui(ui);
        // M9.64: the file dialog asked for this frame shows now, over the window.
        self.app.show_dialogs(frame);
    }

    fn raw_input_hook(
        &mut self,
        ctx: &eframe::egui::Context,
        raw_input: &mut eframe::egui::RawInput,
    ) {
        self.app.native_menu_input(ctx);
        self.app.capture_input(raw_input);
        self.app.framework_input(ctx);
    }
}

/// M9.65: a ready update starts its helper once DiscCraft is going (craft-update; dropping its updater would too, this
/// makes it independent of when eframe drops the app).
impl Drop for AppWrapper {
    fn drop(&mut self) {
        self.app.exiting();
    }
}

/// What the command line asks for: a project (or media file) to open, and the control channel's port (M9.74).
#[derive(Debug, Default, PartialEq, Eq)]
struct Launch {
    path: Option<PathBuf>,
    control: Option<u16>,
}

impl Launch {
    /// `[PROJECT] [--control <PORT>]`, in any order.
    fn parse(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<Self, String> {
        let mut launch = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == "--control" {
                let port = args
                    .next()
                    .and_then(|port| port.to_str().and_then(|port| port.parse::<u16>().ok()))
                    .filter(|port| *port != 0)
                    .ok_or_else(|| "--control needs a port number (1 to 65535)".to_owned())?;
                launch.control = Some(port);
            } else if launch.path.is_none() {
                launch.path = Some(PathBuf::from(arg));
            }
        }
        Ok(launch)
    }
}

fn main() -> ExitCode {
    // M9.65: on Windows the update helper is a copy of this program started with `--finish-update`: it waits for
    // DiscCraft to exit, installs the update and starts the new DiscCraft.
    #[cfg(windows)]
    {
        let arguments: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        if let Some(result) =
            craft_update::self_update::finish(&disccraft_ui_egui::UPDATE_APP, &arguments)
        {
            return if result.is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
    }
    // A crash leaves the session log behind (Help ▸ Reveal Log Files… shows the folder).
    install_crash_log();
    let launch = match Launch::parse(std::env::args_os().skip(1)) {
        Ok(launch) => launch,
        Err(error) => {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "DiscCraft: {error}
usage: disccraft [PROJECT] [--control <PORT>]"
            );
            return ExitCode::from(2);
        }
    };
    // M9.72: a DiscCraft already running takes the project (or, without one, just comes to the front); this launch ends.
    // A launch with a control channel (M9.74) keeps its own window: an agent asked for this one.
    if launch.control.is_none() && disccraft_ui_egui::instance::hand_off(launch.path.as_deref()) {
        return ExitCode::SUCCESS;
    }

    // M6.1091: what the window is opened with is looked for first. Without it winit panics, or names no package.
    #[cfg(target_os = "linux")]
    if let Some(missing) = disccraft_platform::window_libraries::missing_for_a_window() {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "DiscCraft cannot open its window.\n{missing}"
        );
        return ExitCode::FAILURE;
    }

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("DiscCraft")
            // Like Encore, start maximized; the panels take their share of the screen.
            .with_inner_size([1280.0, 800.0])
            .with_maximized(true)
            // Files dragged in from Explorer are imported into the project (as in Encore).
            .with_drag_and_drop(true)
            // The application icon (assets/app-icon) on the window and the taskbar, and the ID the Linux desktop
            // file names (Wayland app ID, X11 window class).
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!(
                    "../../../assets/app-icon/hicolor/256x256/apps/io.github.mOqOm.DiscCraft.png"
                ))
                .unwrap_or_default(),
            )
            .with_app_id("io.github.mOqOm.DiscCraft"),
        ..Default::default()
    };

    match eframe::run_native(
        "DiscCraft",
        options,
        Box::new(move |cc| Ok(Box::new(AppWrapper::new(cc, launch)))),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            use std::io::Write;
            // A closed error stream is not a reason to panic.
            let _ = writeln!(std::io::stderr(), "DiscCraft could not start: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::Launch;
    use std::path::PathBuf;

    fn parse(args: &[&str]) -> Result<Launch, String> {
        Launch::parse(args.iter().map(std::ffi::OsString::from))
    }

    #[test]
    fn the_command_line_names_a_project_and_a_control_port() {
        assert_eq!(parse(&[]).unwrap(), Launch::default());
        let launch = parse(&["disc.dcproj", "--control", "9886"]).unwrap();
        assert_eq!(launch.path, Some(PathBuf::from("disc.dcproj")));
        assert_eq!(launch.control, Some(9886));
        assert_eq!(parse(&["--control", "9886"]).unwrap().path, None);
        for bad in [
            &["--control"][..],
            &["--control", "0"],
            &["--control", "port"],
            &["--control", "70000"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
