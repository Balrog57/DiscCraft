//! Video output to another display (Encore: Preferences ▸ Audio/Video Output ▸ Video Devices, where a connected
//! monitor shows the preview full screen).
//!
//! What the Monitor shows of a title (the timeline's picture, or the title a preview plays) is also shown in a
//! window of its own: full screen on the display chosen in the preferences, or as an ordinary window to put
//! anywhere. Esc in that window turns the output off. Menus are not sent out, only titles' pictures.

use crate::app::DiscCraftApp;
use crate::i18n::tl;

use disccraft_platform::Display;
use egui::{ViewportBuilder, ViewportId};

/// Where the video goes out, as kept in the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum VideoOutput {
    /// Nowhere but DiscCraft's own panels.
    #[default]
    Off,
    /// A window of its own.
    Window,
    /// Full screen on display `n` (from 1, in the system's order).
    Display(u32),
}

impl VideoOutput {
    /// From the number kept in the settings: 0 a window, `n` display `n`; `None` off.
    pub(crate) fn from_setting(setting: Option<u32>) -> Self {
        match setting {
            None => Self::Off,
            Some(0) => Self::Window,
            Some(display) => Self::Display(display.min(64)),
        }
    }

    /// The number kept in the settings.
    pub(crate) fn setting(self) -> Option<u32> {
        match self {
            Self::Off => None,
            Self::Window => Some(0),
            Self::Display(display) => Some(display),
        }
    }
}

/// The picture that goes out: the texture, the screen's aspect ratio (width over height), and whether the
/// picture is fitted into that screen in its own shape (a slide) instead of filling it.
pub(crate) type VideoFrame = (egui::TextureHandle, f32, bool);

/// Display `number` (from 1, in the system's order); `None` when it is not there (unplugged).
pub(crate) fn display(number: u32) -> Option<Display> {
    let index = usize::try_from(number).ok()?.checked_sub(1)?;
    disccraft_platform::displays().get(index).copied()
}

/// Where `display` is in the points of a window with `scale` pixels to the point. Each window has the scaling of the
/// display it is on.
pub(crate) fn in_points(display: Display, scale: f32) -> egui::Rect {
    let scale = scale.max(0.1);
    egui::Rect::from_min_size(
        egui::pos2(display.x as f32 / scale, display.y as f32 / scale),
        egui::vec2(display.width as f32 / scale, display.height as f32 / scale),
    )
}

/// Where a window has to go to cover `display`, in its own points (`scale` pixels each); `None` when it covers it
/// (`now`: where its inside is).
fn to_cover(display: Display, scale: f32, now: Option<egui::Rect>) -> Option<egui::Rect> {
    let wanted = in_points(display, scale);
    let placed = now.is_some_and(|now| {
        (now.min - wanted.min).length() < 2.0 && (now.size() - wanted.size()).length() < 2.0
    });
    (!placed).then_some(wanted)
}

/// Moves and sizes the window of the pass `ctx` is in to cover `display`, when it does not (just opened, another display
/// chosen, one whose size changed). M6.1063: reckoned in the main window's points, with the two displays at different
/// scalings the window went to the wrong place at the wrong size, over and over.
pub(crate) fn cover(ctx: &egui::Context, display: Display) {
    let now = ctx.input(|input| input.viewport().inner_rect);
    if let Some(wanted) = to_cover(display, ctx.pixels_per_point(), now) {
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(wanted.min));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(wanted.size()));
    }
}

/// The largest rectangle of `aspect` inside `area`, centred.
fn fitted(area: egui::Rect, aspect: f32) -> egui::Rect {
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        16.0 / 9.0
    };
    let (width, height) = (area.width(), area.height());
    let size = if width / height.max(1.0) > aspect {
        egui::vec2(height * aspect, height)
    } else {
        egui::vec2(width, width / aspect)
    };
    egui::Rect::from_center_size(area.center(), size)
}

/// How often the video output on a display is put back above the taskbar.
const RAISE_EVERY: std::time::Duration = std::time::Duration::from_millis(500);

/// Puts the video output window (titled `title`) back above the other windows and the taskbar, at most every
/// [`RAISE_EVERY`], and asks to be drawn again by then. The system raises a display's taskbar over a window that
/// covers the display whenever that window is not the active one (DiscCraft's own window is, while it is used).
fn keep_above_the_taskbar(ctx: &egui::Context, title: &str) {
    let id = egui::Id::unique("disccraft_video_output_raised");
    let now = std::time::Instant::now();
    let due = ctx
        .data(|data| data.get_temp::<std::time::Instant>(id))
        .is_none_or(|last| now.duration_since(last) >= RAISE_EVERY);
    if due {
        let _ = disccraft_platform::keep_on_top(title);
        ctx.data_mut(|data| data.insert_temp(id, now));
    }
    ctx.request_repaint_after(RAISE_EVERY);
}

impl DiscCraftApp {
    /// Draws the video output window while the output is on. Called once a frame, after the panels.
    pub(crate) fn video_output_window(&mut self, ctx: &egui::Context) {
        let output = self.video_output;
        if output == VideoOutput::Off {
            return;
        }
        // "Disable video output when in the background": no window while none of DiscCraft's is in front.
        let in_front = ctx.input(|input| {
            input
                .raw
                .viewports
                .values()
                .any(|viewport| viewport.focused == Some(true))
        });
        if !self.video_output_in_background && !in_front {
            return;
        }
        let title = tl!("Video Output");
        let mut builder = ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([960.0, 540.0]);
        // A display was chosen and is there: a window without a frame that covers it exactly (in points). The
        // window system's own full screen is not used: asked for together with a position, it was not taken
        // (seen on Windows: the window stayed at its first size on the chosen display).
        let mut chosen = None;
        let mut on_top = false;
        if let VideoOutput::Display(number) = output
            && let Some(found) = display(number)
        {
            let place = in_points(found, ctx.pixels_per_point());
            builder = builder
                .with_position(place.min)
                .with_inner_size(place.size())
                .with_decorations(false);
            chosen = Some(found);
            // Above the other windows and the display's taskbar (M6.426), unless DiscCraft's own window is on that
            // display: the picture would then hide it for good.
            let main = ctx.input(|input| input.viewport().outer_rect);
            on_top = !main.is_some_and(|main| place.contains(main.center()));
        }
        if on_top {
            builder = builder.with_window_level(egui::WindowLevel::AlwaysOnTop);
        }
        let frame = self.video_out_frame.clone();
        let turn_off = ctx.show_viewport_immediate(
            ViewportId::from_hash_of("disccraft_video_output"),
            builder,
            |ui, class| {
                // M9.54: Escape turns the output off as before. (Shown inside the main window, the main window's
                // keys are its.)
                if class != egui::ViewportClass::EmbeddedWindow {
                    crate::framework::host_window(ui);
                    crate::framework::give_back_escape(ui.ctx());
                }
                let off = ui.ctx().input(|input| {
                    input.viewport().close_requested() || input.key_pressed(egui::Key::Escape)
                });
                if let Some(display) = chosen {
                    cover(ui.ctx(), display);
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(crate::theme::PICTURE_BLACK))
                    .show(ui, |ui| {
                        let Some((texture, aspect, own_shape)) = &frame else {
                            return;
                        };
                        let screen = fitted(ui.max_rect(), *aspect);
                        if *own_shape {
                            crate::project_panel::draw_fitted(ui.painter(), screen, texture);
                        } else {
                            ui.painter().image(
                                texture.id(),
                                screen,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                crate::theme::NO_TINT,
                            );
                        }
                    });
                off
            },
        );
        if turn_off {
            self.set_video_output(VideoOutput::Off);
            self.status = tl!("Video output turned off").to_owned();
        } else if on_top {
            keep_above_the_taskbar(ctx, title);
        }
    }

    /// Chooses where the video goes out, and keeps the choice.
    pub(crate) fn set_video_output(&mut self, output: VideoOutput) {
        self.video_output = output;
        if let Err(error) =
            crate::workspace::save_video_output(output.setting(), self.video_output_in_background)
        {
            self.status = error;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{VideoOutput, fitted, in_points, to_cover};
    use disccraft_platform::Display;

    /// M6.1063: from a notebook at 200 % to a television at 100 % beside it, and back: the window covers the display and
    /// stays. (A window on Windows: moved to a display of another scaling it keeps its size in points.)
    #[test]
    fn the_picture_covers_a_display_of_another_scaling() {
        let screen = |x, width, height| Display {
            x,
            y: 0,
            width,
            height,
            primary: x == 0,
        };
        let displays = [
            (screen(0, 2880, 1800), 2.0),
            (screen(2880, 1920, 1080), 1.0),
        ];
        // Put at `to` (pixels) from a display of the scaling `from`: the size asked for, then what Windows makes of it
        // where the display has another scaling, and that scaling.
        let put = |to: egui::Rect, from: f32| {
            let on = displays.iter().find(|(display, _)| {
                in_points(*display, 1.0).contains(to.min + egui::vec2(1.0, 1.0))
            });
            let there = on.map_or(from, |(_, scale)| *scale);
            (
                egui::Rect::from_min_size(to.min, to.size() * there / from),
                there,
            )
        };
        let others = displays.iter().rev().map(|(_, scale)| *scale);
        for ((display, _), main) in displays.iter().zip(others) {
            // Opened as the main window's points say, which is on the other display.
            let (mut window, mut scale) = put(in_points(*display, main) * main, main);
            let mut moves = 0;
            while moves < 8
                && let Some(wanted) = to_cover(*display, scale, Some(window / scale))
            {
                moves += 1;
                (window, scale) = put(wanted * scale, scale);
            }
            assert!(moves < 8, "{window:?}");
            assert_eq!(window, in_points(*display, 1.0));
        }
    }

    #[test]
    fn the_output_is_kept_as_a_number_and_the_picture_fits_the_screen() {
        for output in [
            VideoOutput::Off,
            VideoOutput::Window,
            VideoOutput::Display(1),
            VideoOutput::Display(3),
        ] {
            assert_eq!(VideoOutput::from_setting(output.setting()), output);
        }
        assert_eq!(
            VideoOutput::from_setting(Some(9999)),
            VideoOutput::Display(64)
        );
        // A 16:9 picture on a 4:3 screen is letterboxed; a 4:3 one on a 16:9 screen is pillarboxed.
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1600.0, 1200.0));
        let wide = fitted(screen, 16.0 / 9.0);
        assert!((wide.width() - 1600.0).abs() < 0.5 && (wide.height() - 900.0).abs() < 0.5);
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1920.0, 1080.0));
        let narrow = fitted(screen, 4.0 / 3.0);
        assert!((narrow.width() - 1440.0).abs() < 0.5 && (narrow.height() - 1080.0).abs() < 0.5);
        assert!(fitted(screen, f32::NAN).width() > 0.0);
    }
}
