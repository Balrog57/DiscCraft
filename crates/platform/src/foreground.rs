//! Letting another process bring its window to the front (M9.72). A later launch of DiscCraft (a project
//! double-clicked in Explorer) may take the foreground; it passes that right to the running DiscCraft it hands the
//! project to, so that DiscCraft's window comes forward instead of only flashing on the taskbar.
//!
//! Windows: `AllowSetForegroundWindow` (user32), as the Windows API documentation describes it. Other systems:
//! nothing to pass (the window system decides).

/// Lets the process `pid` set the foreground window: whether the system took it.
pub fn allow_foreground(pid: u32) -> bool {
    imp::allow(pid)
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

    pub(super) fn allow(pid: u32) -> bool {
        // SAFETY: a call with a plain process id; the system reads nothing of this process's memory. A process that
        // may not pass the right (it is not in front itself) gets an error, which is the answer.
        unsafe { AllowSetForegroundWindow(pid) }.is_ok()
    }
}

#[cfg(not(windows))]
mod imp {
    pub(super) fn allow(_pid: u32) -> bool {
        false
    }
}
