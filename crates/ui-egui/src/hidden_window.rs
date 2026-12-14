//! What goes on while DiscCraft's window is minimized (M6.1000). eframe then draws nothing and does not call
//! [`DiscCraftApp::ui`] at all, only the app's `logic`, so whatever waits for a pass of the window waited until it came
//! back: a project double-clicked in Explorer did nothing to be seen, the taskbar button stood still, and the disc of a
//! finished build was not written until somebody looked.

use crate::app::DiscCraftApp;
use egui::{Context, ViewportCommand};
use std::time::Duration;

/// How soon a minimized window looks at its job again.
const LOOK_AGAIN: Duration = Duration::from_millis(250);

/// Whether the window is hidden (minimized, or under others on a Mac), so that its `ui` is not called.
pub(crate) fn is_hidden(ctx: &Context) -> bool {
    ctx.input(|input| input.viewport().visible()) == Some(false)
}

/// The window comes back from the taskbar, in front.
pub(crate) fn come_forward(ctx: &Context) {
    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(ViewportCommand::Focus);
}

impl DiscCraftApp {
    /// From eframe's `logic`, after the window's close was decided ([`Self::close_decision`]): while the window is
    /// hidden, what a pass of it would do for a job that runs (nothing here may draw), and what brings it back. A later
    /// launch's project, and the questions a close asks, then come with the window's next pass.
    pub fn while_hidden(&mut self, ctx: &Context) {
        if !is_hidden(ctx) {
            return;
        }
        // The window was closed from the taskbar and has something to ask first.
        #[cfg(not(target_arch = "wasm32"))]
        let launched = self
            .instance
            .as_mut()
            .is_some_and(crate::instance::Instance::waits);
        #[cfg(target_arch = "wasm32")]
        let launched = false;
        if launched || self.pending_action.is_some() {
            come_forward(ctx);
            return;
        }
        // An agent drives the window (`--control`): its requests are answered by a pass, hidden or not.
        if self
            .control
            .as_mut()
            .is_some_and(crate::control::Control::waits)
        {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
        if !self.job_running() && !self.transcode_job.is_running() {
            self.keep_awake(true);
            return;
        }
        crate::i18n::set_current(self.language);
        self.poll_transcode_now(ctx);
        if let Some(result) = self.build_job.poll() {
            self.handle_build_result(result);
        }
        self.poll_writing(ctx);
        let running = self.job_running();
        self.update_taskbar(ctx, running);
        self.keep_awake(true);
        if running || self.transcode_job.is_running() {
            ctx.request_repaint_after(LOOK_AGAIN);
        }
    }
}
