//! ディスク書き込みの OS API（unsafe を許す唯一の crate）。
//!
//! 層: L5（docs/architecture.md §5）。
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod awake;
#[cfg(target_os = "linux")]
mod awake_desktop;
pub mod burn;
mod cuda;
pub mod default_app;
pub mod disk_room;
pub mod displays;
pub mod file_panel;
pub mod foreground;
pub mod gpu_convert;
pub mod hw_video;
pub mod memory;
pub mod mmc;
pub mod nvdec;
mod nvenc;
pub mod taskbar;
#[cfg(target_os = "linux")]
pub mod window_libraries;

pub use awake::{Awake, awake_during, stay_awake};
pub use burn::{BurnError, BurnRequest, BurnStep, LayerBoundary, Media, MediaKind, Recorder};
#[cfg(not(windows))]
pub use default_app::open_address;
pub use default_app::open_with_default_app;
pub use displays::{Display, displays, keep_on_top};
pub use file_panel::no_file_panel;
pub use foreground::allow_foreground;
pub use gpu_convert::{gpu_adapter, use_gpu_conversion};
pub use hw_video::{
    HardwareSpeed, HwCodec, HwPacket, HwVideoConfig, HwVideoEncoder, gpu_transcode_factory,
    gpu_transcodes, hardware_encoders, hardware_h264_encoders, hardware_speed, set_hardware_speed,
    use_for_transcodes,
};
pub use memory::{bound_transcodes_by_memory, installed_memory_bytes};
pub use nvdec::{
    GpuColours, GpuMoments, GpuPlace, GpuScale, GpuSourceCodec, GpuTaps, GpuTimes, GpuTranscoder,
};
