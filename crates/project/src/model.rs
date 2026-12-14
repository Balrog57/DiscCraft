use crate::ids::{AssetId, MenuId, TimelineId};
use crate::io::ProjectError;
use crate::link::Link;
use filmcraft_time::{FrameRate, Tick};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Disc family being authored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum DiscKind {
    /// DVD-Video.
    #[default]
    Dvd,
    /// Blu-ray.
    BluRay,
}

/// Broadcast video standard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum VideoStandard {
    /// NTSC.
    #[default]
    Ntsc,
    /// PAL.
    Pal,
}

/// Target disc capacity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Capacity {
    /// Single-layer DVD.
    #[default]
    Dvd5,
    /// Dual-layer DVD.
    Dvd9,
    /// Single-layer Blu-ray.
    Bd25,
    /// Dual-layer Blu-ray.
    Bd50,
    /// BDXL, three layers (100 GB).
    Bd100,
    /// BDXL, single-sided four layers (128 GB).
    Bd128,
    /// User-supplied byte capacity.
    Custom {
        /// Exact byte limit.
        bytes: u64,
    },
}

impl Capacity {
    /// Approximate usable byte capacity.
    pub fn bytes(&self) -> u64 {
        match self {
            Capacity::Dvd5 => 4_700_000_000,
            Capacity::Dvd9 => 8_540_000_000,
            Capacity::Bd25 => 25_025_314_816,
            Capacity::Bd50 => 50_050_629_632,
            Capacity::Bd100 => 100_103_356_416,
            Capacity::Bd128 => 128_001_769_472,
            Capacity::Custom { bytes } => *bytes,
        }
    }

    /// The capacities offered for a disc kind, smallest first (DVD: 1 or 2 layers; Blu-ray: 1, 2, and BDXL 3 or
    /// 4 layers).
    pub fn choices(kind: DiscKind) -> &'static [Capacity] {
        match kind {
            DiscKind::Dvd => &[Capacity::Dvd5, Capacity::Dvd9],
            DiscKind::BluRay => &[
                Capacity::Bd25,
                Capacity::Bd50,
                Capacity::Bd100,
                Capacity::Bd128,
            ],
        }
    }

    /// The sizes a custom capacity can be on a disc kind, in bytes (Encore's Size ▸ Custom): from 1 MB to a
    /// single-layer DVD (a larger DVD is DVD9, whose layer break is set) or a four-layer BDXL.
    pub fn custom_range(kind: DiscKind) -> std::ops::RangeInclusive<u64> {
        match kind {
            DiscKind::Dvd => 1_000_000..=Capacity::Dvd5.bytes(),
            DiscKind::BluRay => 1_000_000..=Capacity::Bd128.bytes(),
        }
    }
}

/// Global disc settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DiscSettings {
    /// Disc name (Encore's Disc "Name"). Also the volume label of an ISO image when it has ASCII letters or digits.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Free description of the disc (kept in the project only).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Disc family.
    #[serde(default)]
    pub kind: DiscKind,
    /// Video standard.
    #[serde(default)]
    pub standard: VideoStandard,
    /// Capacity target.
    #[serde(default)]
    pub capacity: Capacity,
    /// Region codes; empty means region free.
    #[serde(default)]
    pub regions: Vec<u8>,
    /// First-play link.
    #[serde(default)]
    pub first_play: Link,
    /// Title-remote link.
    #[serde(default)]
    pub title_remote: Link,
    /// Where to go when the title the first play leads to has finished, instead of that title's end action
    /// (Encore's disc Override). Used when the first play plays a title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_play_override: Option<Link>,
    /// 16:9 (anamorphic) titles instead of 4:3. Menus stay 4:3.
    #[serde(default)]
    pub widescreen: bool,
    /// Remote operations prohibited on the whole disc (first play, every title and every menu; DVD).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prohibited_ops: Vec<crate::UserOp>,
    /// The audio track (1 to 8) the disc selects when it starts; `None` leaves the player's choice (Encore's
    /// "Set Audio").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_default: Option<u8>,
    /// The language (ISO 639-1, `ja`) of audio that has none of its own: a video's own soundtrack, a slideshow's
    /// audio and an audio track whose language is empty (Encore writes the language of every audio stream).
    /// `None` follows DiscCraft's display language when the disc is built (the build is told it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_language: Option<String>,
    /// Where a dual-layer DVD (DVD-9) goes from layer 0 to layer 1 (Encore's ブレークポイント 手動): a point of a
    /// timeline, where the build starts a cell (and a GOP) so the break can fall there. `None` lets the build
    /// choose (自動: the first cell boundary past the middle of the image).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_break: Option<LayerBreakPoint>,
    /// The parental level of a DVD (1 to 8; 0: none). A player set to a lower level asks for its password before
    /// the disc plays, and stops when it is not given.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub parental_level: u8,
    /// The subtitle the disc selects when it starts (Encore's "Set Subtitle").
    #[serde(default, skip_serializing_if = "SubtitleDefault::is_no_change")]
    pub subtitle_default: SubtitleDefault,
    /// How automatic routing moves between buttons (Encore's Preferences ▸ Menus ▸ Button Routing; DiscCraft keeps
    /// it with the project so every computer builds the same disc).
    #[serde(default, skip_serializing_if = "crate::menu::RouteOptions::is_default")]
    pub routing: crate::menu::RouteOptions,
    /// How new buttons are named (Encore's Preferences ▸ Menus ▸ Button Sync Defaults).
    #[serde(
        default,
        skip_serializing_if = "crate::menu::ButtonDefaults::is_default"
    )]
    pub button_defaults: crate::menu::ButtonDefaults,
    /// The video of a Blu-ray disc's titles (Encore's Blu-ray transcode settings): SD MPEG-2, or HD H.264.
    #[serde(default, skip_serializing_if = "BdVideo::is_sd")]
    pub bd_video: BdVideo,
    /// How a Blu-ray disc's HD titles are coded (Encore's Project Settings ▸ Codec, M12.28): automatically (H.264,
    /// MPEG-2 for 1080i), H.264 (1080i too, coded interlaced), or MPEG-2 (every format; the progressive ones since
    /// M10.39).
    #[serde(default, skip_serializing_if = "BdCodec::is_auto")]
    pub bd_codec: BdCodec,
    /// Fail if the Blu-ray HD multiplexer would discard audio units at the end of a title.
    /// This does not disable transcoding or override an explicit timeline edit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bd_reject_audio_tail: bool,
    /// Refuse the Dolby Digital fallback for FLAC files on Blu-ray timeline audio tracks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bd_require_flac_lpcm: bool,
    /// For an HD Blu-ray, keep a title clip's video or require an explicit transcode preset.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bd_source_video_only: bool,
    /// The folder whose files go on the disc beside the video, for a computer to read (Encore's Build panel:
    /// DVD-ROM content / BD-ROM content). Its files are in the disc's root, its folders with them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rom_content: Option<String>,
    /// The disc's label (M6.509, DiscCraft's own: Encore makes no labels): the DesignCraft document or PSD that
    /// File ▸ Create Disc Label… made for the project, or one linked to it. Saved with the project, with its path
    /// relative to the project file beside it ("relativeDiscLabel"), so a project moved together with it still
    /// finds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_label: Option<String>,
    /// The dual-layer DVD image last built from the project and its layer break, read back from it (M6.515): kept
    /// with the project, so that the Build panel shows it and writing that image to a dual-layer disc uses it after
    /// the project is opened again. Its path relative to the project file is saved beside it ("relativeImage").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_layer_break: Option<crate::ImageLayerBreak>,
}

/// The coding of a Blu-ray disc's HD video (Encore's Project Settings ▸ Codec, M12.28).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BdCodec {
    /// H.264, and MPEG-2 for SD and the interlaced 1080 formats (as before M12.28).
    #[default]
    Auto,
    /// H.264 for every format, the interlaced ones coded as interlaced frames (SD too: M10.41).
    H264,
    /// MPEG-2 for every format: the interlaced ones as 59.94i / 50i, the progressive ones (1080p, 720p) as
    /// progressive sequences (M10.39; before it they stayed H.264).
    Mpeg2,
}

impl BdCodec {
    /// Every choice, in Encore's order after the automatic one.
    pub const ALL: [BdCodec; 3] = [BdCodec::Auto, BdCodec::H264, BdCodec::Mpeg2];

    /// The default: automatic.
    #[must_use]
    pub fn is_auto(&self) -> bool {
        *self == BdCodec::Auto
    }

    /// Whether video `video` is coded as MPEG-2 with this choice (else H.264): automatically SD and the interlaced
    /// 1080 formats.
    #[must_use]
    pub fn mpeg2(self, video: BdVideo) -> bool {
        match self {
            BdCodec::Auto => video.interlaced() || video.is_sd(),
            BdCodec::Mpeg2 => true,
            BdCodec::H264 => false,
        }
    }

    /// The name in command parameters.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            BdCodec::Auto => "auto",
            BdCodec::H264 => "h264",
            BdCodec::Mpeg2 => "mpeg2",
        }
    }

    /// The choice named `id` ([`BdCodec::id`]).
    #[must_use]
    pub fn from_id(id: &str) -> Option<BdCodec> {
        BdCodec::ALL.into_iter().find(|codec| codec.id() == id)
    }
}

/// The video format of a Blu-ray disc's titles (its codec is [`BdCodec`]'s). 1080p 23.976 / 24 (1920 or 1440 wide)
/// and the 720p formats are the progressive ones the Blu-ray standard allows, 1080i 59.94 / 50 (1920 or 1440 wide)
/// the interlaced ones; 1080p 25 / 29.97 / 50 / 59.94 are outside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BdVideo {
    /// SD MPEG-2 at the TV standard's size (720 x 480 or 720 x 576), as on DVD.
    #[default]
    #[serde(rename = "sd")]
    Sd,
    /// 1920 x 1080, 23.976 frames per second.
    #[serde(rename = "1080p23.976")]
    Hd1080p23,
    /// 1920 x 1080, 24 frames per second.
    #[serde(rename = "1080p24")]
    Hd1080p24,
    /// 1920 x 1080 interlaced, 59.94 fields (29.97 frames) per second, MPEG-2.
    /// (`1080p29.97` in a project file is read as this: the progressive format DiscCraft once offered is outside
    /// the Blu-ray standard, which has 29.97 frames a second at 1920 x 1080 only as 59.94i.)
    #[serde(rename = "1080i59.94", alias = "1080p29.97")]
    Hd1080i59,
    /// 1920 x 1080 interlaced, 50 fields (25 frames) per second, MPEG-2.
    /// (`1080p25` in a project file is read as this.)
    #[serde(rename = "1080i50", alias = "1080p25")]
    Hd1080i50,
    /// 1280 x 720, 59.94 frames per second. (`1080p59.94` in a project file, a format outside the Blu-ray standard
    /// that DiscCraft once offered, is read as this: the standard's format with that many frames a second.)
    #[serde(rename = "720p59.94", alias = "1080p59.94")]
    Hd720p59,
    /// 1280 x 720, 50 frames per second. (`1080p50` in a project file is read as this.)
    #[serde(rename = "720p50", alias = "1080p50")]
    Hd720p50,
    /// 1280 x 720, 23.976 frames per second.
    #[serde(rename = "720p23.976")]
    Hd720p23,
    /// 1280 x 720, 24 frames per second.
    #[serde(rename = "720p24")]
    Hd720p24,
    /// 1440 x 1080 shown 16:9 (pixels 4:3 wide: HDV's and AVCHD's size), 23.976 frames per second (M10.40).
    #[serde(rename = "1440p23.976")]
    Hd1440p23,
    /// 1440 x 1080 shown 16:9, 24 frames per second.
    #[serde(rename = "1440p24")]
    Hd1440p24,
    /// 1440 x 1080 shown 16:9, interlaced, 59.94 fields (29.97 frames) per second.
    #[serde(rename = "1440i59.94")]
    Hd1440i59,
    /// 1440 x 1080 shown 16:9, interlaced, 50 fields (25 frames) per second.
    #[serde(rename = "1440i50")]
    Hd1440i50,
}

impl BdVideo {
    /// Every format, SD first.
    pub const ALL: [BdVideo; 13] = [
        BdVideo::Sd,
        BdVideo::Hd1080p23,
        BdVideo::Hd1080p24,
        BdVideo::Hd1080i59,
        BdVideo::Hd1080i50,
        BdVideo::Hd1440p23,
        BdVideo::Hd1440p24,
        BdVideo::Hd1440i59,
        BdVideo::Hd1440i50,
        BdVideo::Hd720p59,
        BdVideo::Hd720p50,
        BdVideo::Hd720p23,
        BdVideo::Hd720p24,
    ];

    /// Whether the format is interlaced 1080 lines (59.94i / 50i, 1920 or 1440 wide): its frames, 29.97 or 25 a
    /// second, are coded as interlaced pictures (MPEG-2 automatically, or H.264).
    pub fn interlaced(self) -> bool {
        matches!(
            self,
            BdVideo::Hd1080i59 | BdVideo::Hd1080i50 | BdVideo::Hd1440i59 | BdVideo::Hd1440i50
        )
    }

    /// The width the format's video is coded at: 1440 for the 1440 x 1080 formats (shown 16:9 in the 1920 x 1080
    /// frame of [`BdVideo::hd`]: the disc's graphics stay 1920 wide), else the HD frame's; `None` for SD.
    pub fn video_width(self) -> Option<u32> {
        match self {
            BdVideo::Hd1440p23 | BdVideo::Hd1440p24 | BdVideo::Hd1440i59 | BdVideo::Hd1440i50 => {
                Some(1440)
            }
            other => other.hd().map(|(width, ..)| width),
        }
    }

    /// Whether this is SD (nothing written to the project file).
    pub fn is_sd(&self) -> bool {
        *self == BdVideo::Sd
    }

    /// A profile with the same coded dimensions and the source's exact frame rate (M6.701, from GitHub PR #44): at
    /// 1080 lines a 29.97 or 25 frames/s source takes 1080i59.94 / 1080i50 (the Blu-ray formats at those rates carry
    /// progressive frames as two fields each); a rate no format has at that size (50 or 59.94 at 1080, 30) has none.
    pub fn with_source_frame_rate(self, num: u32, den: u32) -> Option<Self> {
        let (_, height, ..) = self.hd()?;
        let width = self.video_width()?;
        if num == 0 || den == 0 {
            return None;
        }
        Self::ALL.into_iter().find(|video| {
            video.video_width() == Some(width)
                && video.hd().is_some_and(|(_, h, n, d)| {
                    h == height && u64::from(n) * u64::from(den) == u64::from(num) * u64::from(d)
                })
        })
    }

    /// The name in project files and commands.
    pub fn id(self) -> &'static str {
        match self {
            BdVideo::Sd => "sd",
            BdVideo::Hd1080p23 => "1080p23.976",
            BdVideo::Hd1080p24 => "1080p24",
            BdVideo::Hd1080i59 => "1080i59.94",
            BdVideo::Hd1080i50 => "1080i50",
            BdVideo::Hd720p59 => "720p59.94",
            BdVideo::Hd720p50 => "720p50",
            BdVideo::Hd720p23 => "720p23.976",
            BdVideo::Hd720p24 => "720p24",
            BdVideo::Hd1440p23 => "1440p23.976",
            BdVideo::Hd1440p24 => "1440p24",
            BdVideo::Hd1440i59 => "1440i59.94",
            BdVideo::Hd1440i50 => "1440i50",
        }
    }

    /// The format named `id`.
    pub fn from_id(id: &str) -> Option<BdVideo> {
        BdVideo::ALL.into_iter().find(|video| video.id() == id)
    }

    /// The HD frame size and frame rate (numerator, denominator); `None` for SD. An interlaced format's rate is
    /// its frames' (29.97 for 59.94i, 25 for 50i). The frame is the menus' and subtitles' and what the pictures
    /// are fitted to: 1920 x 1080 for the 1440 x 1080 formats too, whose video is coded narrower
    /// ([`BdVideo::video_width`]).
    pub fn hd(self) -> Option<(u32, u32, u32, u32)> {
        match self {
            BdVideo::Sd => None,
            BdVideo::Hd1080p23 => Some((1920, 1080, 24_000, 1001)),
            BdVideo::Hd1080p24 => Some((1920, 1080, 24, 1)),
            BdVideo::Hd1080i59 => Some((1920, 1080, 30_000, 1001)),
            BdVideo::Hd1080i50 => Some((1920, 1080, 25, 1)),
            BdVideo::Hd720p59 => Some((1280, 720, 60_000, 1001)),
            BdVideo::Hd720p50 => Some((1280, 720, 50, 1)),
            BdVideo::Hd720p23 => Some((1280, 720, 24_000, 1001)),
            BdVideo::Hd720p24 => Some((1280, 720, 24, 1)),
            BdVideo::Hd1440p23 => Some((1920, 1080, 24_000, 1001)),
            BdVideo::Hd1440p24 => Some((1920, 1080, 24, 1)),
            BdVideo::Hd1440i59 => Some((1920, 1080, 30_000, 1001)),
            BdVideo::Hd1440i50 => Some((1920, 1080, 25, 1)),
        }
    }
}

/// What a disc does with subtitles when it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SubtitleDefault {
    /// Leave the player's choice.
    #[default]
    NoChange,
    /// Turn subtitles off.
    Off,
    /// Show subtitle track n (1 to 32).
    Stream(u8),
}

impl SubtitleDefault {
    /// Whether this is the default (nothing written to the project file).
    pub fn is_no_change(&self) -> bool {
        *self == SubtitleDefault::NoChange
    }
}

impl DiscSettings {
    /// Frame rate implied by the video standard.
    pub fn frame_rate(&self) -> FrameRate {
        match self.standard {
            VideoStandard::Ntsc => FrameRate::FPS_29_97,
            VideoStandard::Pal => FrameRate::FPS_25,
        }
    }

    /// Whether this is an SD Blu-ray whose titles are H.264 (Encore's NTSC / PAL SD H.264, M10.41): 720 x 480 or
    /// 720 x 576 coded as interlaced frames, encoded by the Blu-ray build as an HD disc's titles are.
    #[must_use]
    pub fn bd_sd_h264(&self) -> bool {
        self.kind == DiscKind::BluRay
            && self.bd_video.is_sd()
            && !self.bd_codec.mpeg2(self.bd_video)
    }

    /// Whether a Blu-ray's titles' video is encoded by the Blu-ray build (HD, or SD as H.264: M10.41) rather than
    /// taken from the DVD's MPEG-2.
    #[must_use]
    pub fn bd_encodes_titles(&self) -> bool {
        self.kind == DiscKind::BluRay && (self.bd_video.hd().is_some() || self.bd_sd_h264())
    }
}

/// Broad asset category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum AssetKind {
    /// Video material.
    Video,
    /// Audio material.
    Audio,
    /// Still image material.
    Image,
    /// Subtitle material.
    Subtitle,
    /// Unknown or other material.
    #[default]
    Other,
}

impl Asset {
    /// The path the asset's media is opened by: the file's path, or for an EffectCraft project shown as a chosen
    /// composition a name under the project file (`<project>.ecproj/<composition>.ecproj`; no such file exists).
    /// The media reader (`disccraft-transcode`) takes that name apart again, so two assets of one project file can
    /// show different compositions. Characters that would split the name (`/`, `\`, `%`) are written `%XX`.
    #[must_use]
    pub fn media_path(&self) -> std::borrow::Cow<'_, str> {
        let is_composition_project = std::path::Path::new(&self.path)
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("ecproj"));
        match self.composition.as_deref() {
            Some(name) if is_composition_project && !name.is_empty() => {
                let mut media = String::with_capacity(self.path.len().saturating_add(name.len()));
                media.push_str(&self.path);
                media.push(std::path::MAIN_SEPARATOR);
                for character in name.chars() {
                    match character {
                        '/' => media.push_str("%2F"),
                        '\\' => media.push_str("%5C"),
                        '%' => media.push_str("%25"),
                        other => media.push(other),
                    }
                }
                media.push_str(".ecproj");
                std::borrow::Cow::Owned(media)
            }
            _ => std::borrow::Cow::Borrowed(&self.path),
        }
    }

    /// [`Asset::media_path`] as a path.
    #[must_use]
    pub fn media_file(&self) -> std::borrow::Cow<'_, std::path::Path> {
        match self.media_path() {
            std::borrow::Cow::Borrowed(path) => {
                std::borrow::Cow::Borrowed(std::path::Path::new(path))
            }
            std::borrow::Cow::Owned(path) => {
                std::borrow::Cow::Owned(std::path::PathBuf::from(path))
            }
        }
    }
}

/// The names of the picture files DiscCraft imports. Vector drawings are rendered at the size they are shown at,
/// PhotoCraft documents composited; M6.797: HEIC (`.hif`: cameras'), AVIF, WebP, GIF (its first picture) and TGA.
pub const IMAGE_EXTENSIONS: [&str; 18] = [
    "png", "jpg", "jpeg", "jpe", "bmp", "tif", "tiff", "psd", "psb", "pcraft", "svg", "heic",
    "heif", "hif", "avif", "webp", "gif", "tga",
];

impl AssetKind {
    /// The kind of the file at `path` (M6.568): what its first bytes say it is, where they name a format DiscCraft
    /// reads ([`AssetKind::from_contents`]), else what its name says ([`AssetKind::guess_from_path`]). A file that
    /// cannot be read (offline, a folder) goes by its name. Reads at most craft-sniff's [`craft_sniff::HEAD`] bytes.
    pub fn of_file(path: &Path) -> Self {
        use std::io::Read;
        let by_name = Self::guess_from_path(path);
        let Ok(file) = std::fs::File::open(path) else {
            return by_name;
        };
        let mut head = Vec::with_capacity(craft_sniff::HEAD);
        if file
            .take(craft_sniff::HEAD as u64)
            .read_to_end(&mut head)
            .is_err()
        {
            return by_name;
        }
        Self::from_contents(&head, path, by_name)
    }

    /// The kind of a file whose first bytes are `head`, named `path`, whose name says `by_name`. The bytes decide
    /// when craft-sniff names a format DiscCraft reads: the pictures (PNG, JPEG, BMP, TIFF, PSD, M6.797: GIF, WebP,
    /// HEIC, AVIF), the sound files
    /// (WAV, MP3, AAC, FLAC, AIFF, Ogg Vorbis, Opus, MPEG-4 audio) and the movie containers (MP4, QuickTime, 3GP,
    /// Matroska, WebM, AVI, MPEG program and transport streams) — a container that may hold sound alone stays a sound
    /// file when its name says so (`.mka`, `.m4a`). The name decides otherwise: a signature DiscCraft does not read
    /// (a JPEG XL, a ZIP), none at all (raw AC-3 and DTS, DV, MPEG elementary streams), and always for subtitle files and
    /// the Craft documents DiscCraft opens (`.ecproj`, `.scraft`, `.pcraft`, `.svg`): text has no signature, and a
    /// script could look like one by chance.
    pub fn from_contents(head: &[u8], path: &Path, by_name: Self) -> Self {
        use craft_sniff::Kind;
        let own_document = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                ["ecproj", "scraft", "pcraft", "svg"]
                    .iter()
                    .any(|own| extension.eq_ignore_ascii_case(own))
            });
        if by_name == AssetKind::Subtitle || own_document {
            return by_name;
        }
        match craft_sniff::identify(head) {
            Some(
                Kind::Png
                | Kind::Jpeg
                | Kind::Bmp
                | Kind::Tiff
                | Kind::Psd
                | Kind::Gif
                | Kind::WebP
                | Kind::Heif
                | Kind::Avif,
            ) => AssetKind::Image,
            Some(
                Kind::Wav
                | Kind::Mp3
                | Kind::Aac
                | Kind::Flac
                | Kind::Aiff
                | Kind::Ogg
                | Kind::Opus
                | Kind::M4a,
            ) => AssetKind::Audio,
            Some(
                Kind::Mp4
                | Kind::QuickTime
                | Kind::ThreeGp
                | Kind::Matroska
                | Kind::WebM
                | Kind::Avi
                // (M6.1074.)
                | Kind::Flv
                | Kind::MpegPs
                | Kind::MpegTs,
            ) => {
                if by_name == AssetKind::Audio {
                    AssetKind::Audio
                } else {
                    AssetKind::Video
                }
            }
            _ => by_name,
        }
    }

    /// Whether the file at `path` can take the place of one of this kind: it is of the same one, or (M6.1044) this is sound
    /// and the file's container is one made for video, which may hold sound alone (its first bytes do not say).
    pub(crate) fn may_be(self, path: &Path) -> bool {
        let found = Self::of_file(path);
        found == self || (self == AssetKind::Audio && found == AssetKind::Video)
    }

    /// Guess an asset kind from a file extension.
    pub fn guess_from_path(path: &Path) -> Self {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        match ext.as_deref() {
            Some("mp4") | Some("mov") | Some("mkv") | Some("mxf") | Some("m2v") | Some("mpg")
            | Some("mpeg") | Some("vob") | Some("m2ts") | Some("ts") | Some("avi") | Some("m4v")
            | Some("webm") | Some("mts") | Some("m2t") | Some("m1v") | Some("mpv")
            // Raw DV (M6.410).
            | Some("dv") | Some("dif")
            // Ogg video: Theora (M6.567). Old mobile phones' 3GP (H.263, M6.563; its name, M6.568).
            | Some("ogv") | Some("3gp") | Some("3g2")
            // The names of camcorders (`.mod`, `.tod`) and DVD recorders (`.vro`), and others of the same containers
            // (M6.1044).
            | Some("mod") | Some("tod") | Some("vro") | Some("mpe") | Some("m2p") | Some("qt") | Some("f4v")
            // Flash Video (M6.1074).
            | Some("flv")
            // EffectCraft compositions are rendered to video.
            | Some("ecproj") => {
                AssetKind::Video
            }
            Some("wav") | Some("ac3") | Some("dts") | Some("aif") | Some("aiff") | Some("mp3") | Some("mpa")
            // (`.m4b`: audiobooks, M6.1044.)
            | Some("m4a") | Some("m4b")
            // Dolby Digital Plus (M6.565), heard through craft-audio's E-AC-3 decoder and converted for a disc.
            | Some("eac3") | Some("ec3")
            // DTS-HD, whose core goes on the disc (M6.1073).
            | Some("dtshd") | Some("dtsma")
            // SoundCraft sessions are mixed down to audio.
            | Some("flac") | Some("scraft")
            // More sound files a tester may have: all go through the same decoders.
            | Some("aac") | Some("mka") | Some("mp2") | Some("ogg") | Some("oga") | Some("opus")
            // Apple's Core Audio Format (M6.825).
            | Some("caf")
            // AIFF-C, Wave64, and NeXT's and Sun's .au / .snd (M6.961).
            | Some("aifc") | Some("w64") | Some("au") | Some("snd")
            => AssetKind::Audio,
            Some(ext) if IMAGE_EXTENSIONS.contains(&ext) => AssetKind::Image,
            // Subtitle files; a .txt is read as a timecoded subtitle script. VobSub (.idx, with its .sub) and PGS
            // (.sup) are a DVD's and a Blu-ray's own subtitles, passed through.
            Some("srt") | Some("vtt") | Some("txt") | Some("idx") | Some("sup")
            // The caption files read with craft-captions (M6.566).
            | Some("ass") | Some("ssa") | Some("scc") | Some("mcc") | Some("stl") | Some("ttml")
            | Some("dfxp") | Some("smi") | Some("sami") => AssetKind::Subtitle,
            _ => AssetKind::Other,
        }
    }
}

/// Imported media asset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    /// Shared object id.
    pub id: AssetId,
    /// Display name.
    pub name: String,
    /// Stored path string.
    pub path: String,
    /// Asset category.
    pub kind: AssetKind,
    /// Whether the file was unavailable when added.
    pub offline: bool,
    /// Free description (kept in the project only).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// A subtitle asset's cues as edited in the project (Encore's subtitle clips added and trimmed in the Monitor):
    /// they take the place of the file's from the first edit on, and the file is left as it is. `None`: the file's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cues: Option<Vec<SubtitleCue>>,
    /// The composition of an EffectCraft project (`.ecproj`) this asset shows; `None`: the one the project has
    /// active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composition: Option<String>,
    /// The video bit rate (kbit/s) this asset is transcoded at (Encore's Transcode Settings: a quality preset of
    /// the asset); `None` is Automatic: the rate that fits the disc. It means nothing for an asset that goes on
    /// the disc as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcode_kbps: Option<u32>,
    /// The pixel aspect ratio (width over height of a pixel) this asset's pictures are taken to have (Encore's
    /// Interpret Footage ▸ Specify pixel aspect ratio); `None` uses the file's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_aspect: Option<(u32, u32)>,
    /// The files this video was transcoded to for a DVD (Encore's Locate Transcoded File ▸ DVD…): a DVD build
    /// takes them in place of the asset's own file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub located_dvd: Option<LocatedTranscode>,
    /// The same for a Blu-ray disc (Locate Transcoded File ▸ Blu-ray…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub located_bluray: Option<LocatedTranscode>,
    /// A picture's alpha channel is ignored (Encore's Interpret Footage ▸ Ignore Alpha Channel): every pixel is
    /// opaque, in menus and slides.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_alpha: bool,
    /// How a video asset's bit rate is kept when it is transcoded (Encore's quality presets: VBR 1 pass, VBR 2
    /// pass, CBR).
    #[serde(default, skip_serializing_if = "TranscodeMode::is_default")]
    pub transcode_mode: TranscodeMode,
    /// What a video asset's sound is made when it is transcoded for a DVD (Encore's transcode settings: Dolby
    /// Digital or PCM).
    #[serde(default, skip_serializing_if = "TranscodeAudio::is_default")]
    pub transcode_audio: TranscodeAudio,
    /// The name of the DVD quality preset the DVD setting above was chosen as (Encore's Transcode Settings ▸ DVD
    /// ▸ Quality Preset), for showing it; `None`: set otherwise or automatic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcode_preset: Option<String>,
    /// A Blu-ray transcode setting of the asset's own (Encore's Transcode Settings ▸ Blu-ray ▸ Quality Preset);
    /// `None`: automatic (the rate that fits the disc).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bluray_transcode: Option<BlurayTranscode>,
    /// The DVD setting is film (Encore's NTSC DV 23.976 presets): the video is made 23.976 progressive pictures a
    /// second, shown by 3:2 pulldown (an NTSC DVD only; with a rate of its own only).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub transcode_film: bool,
    /// The HD format this video's titles are made in on an HD Blu-ray (Encore's Transcode Settings ▸ Blu-ray ▸
    /// Codec / Dimensions / Frame Rate); `None`: the project's ("Use Project Settings"). Never SD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bluray_video: Option<BdVideo>,
    /// The codec this video's titles are made with on an HD Blu-ray (Encore's Transcode Settings ▸ Blu-ray ▸ Codec,
    /// M10.39): its own choice; `None`: the project's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bluray_codec: Option<BdCodec>,
    /// How hard the DVD transcode searches for motion: the quality of the DVD quality preset it was chosen as
    /// (Encore's "High quality" presets' 5, "Low quality" ones' 2), [`MIN_QUALITY`] to [`BEST_QUALITY`].
    #[serde(default = "best_quality", skip_serializing_if = "is_best_quality")]
    pub transcode_quality: u8,
    /// Encore's "Use Maximum Render Quality": its transcodes scale the pictures with the filtered scaler (fine
    /// detail averages out instead of aliasing). M6.649: on unless turned off (Encore's is off): an HD video made
    /// into a DVD came 2 to 3.4 dB nearer a filtered reference for 1 to 3 % more time. Stored only when off, so a
    /// project saved before (which stored it only when on) opens with it on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub max_render_quality: bool,
    /// Encore's "Use Frame Blending": where its transcodes' pictures fall between two of its frames (another frame
    /// rate), the two are mixed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub frame_blend: bool,
    /// The file a menu was made from or edited in (a PSD imported as a menu, or saved from an image editor): part of
    /// its menu, not listed among the assets (Encore shows such a menu as a menu only, M6.399).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub menu_file: bool,
}

/// The best transcode quality (Encore's presets' 5): the encoder's whole motion search.
pub const BEST_QUALITY: u8 = 5;

/// The lowest transcode quality (Encore's quality slider's 1).
pub const MIN_QUALITY: u8 = 1;

fn best_quality() -> u8 {
    BEST_QUALITY
}

fn on() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip_serializing_if takes a reference
fn is_on(value: &bool) -> bool {
    *value
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip_serializing_if takes a reference
fn is_best_quality(quality: &u8) -> bool {
    *quality == BEST_QUALITY
}

/// A Blu-ray transcode setting of an asset's own: its video bit rates and the preset it was chosen as.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlurayTranscode {
    /// The target video bit rate, kbit/s ([`MIN_TRANSCODE_KBPS`] to [`MAX_TRANSCODE_KBPS`]).
    pub kbps: u32,
    /// The peak video bit rate, kbit/s (at least [`BlurayTranscode::kbps`]).
    pub max_kbps: u32,
    /// The name of the quality preset it was chosen as (empty: none).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preset: String,
    /// How hard an MPEG-2 encode searches for motion: the preset's quality (Encore's "Long Form" MPEG-2 presets'
    /// 3, the others' 5).
    #[serde(default = "best_quality", skip_serializing_if = "is_best_quality")]
    pub quality: u8,
    /// How the rate is kept: one-pass VBR (Encore's Blu-ray presets), two-pass VBR or CBR (a preset of the user's).
    #[serde(default, skip_serializing_if = "TranscodeMode::is_default")]
    pub mode: TranscodeMode,
}

/// What a video's sound is made when it is transcoded for a DVD (Encore's transcode settings name it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TranscodeAudio {
    /// Dolby Digital (AC-3), stereo at 192 kbit/s.
    #[default]
    DolbyDigital,
    /// Linear PCM, 48 kHz 16-bit stereo, as converted (1.536 Mbit/s: it takes more of the disc and leaves the
    /// video less).
    Pcm,
}

impl TranscodeAudio {
    /// Every choice.
    pub const ALL: [TranscodeAudio; 2] = [TranscodeAudio::DolbyDigital, TranscodeAudio::Pcm];

    /// The name in command parameters.
    pub fn as_str(self) -> &'static str {
        match self {
            TranscodeAudio::DolbyDigital => "dolbyDigital",
            TranscodeAudio::Pcm => "pcm",
        }
    }

    /// Parses a command parameter.
    pub fn parse(text: &str) -> Option<TranscodeAudio> {
        Self::ALL.into_iter().find(|audio| audio.as_str() == text)
    }

    /// Dolby Digital (nothing to save).
    pub fn is_default(&self) -> bool {
        *self == TranscodeAudio::DolbyDigital
    }
}

/// How a video's bit rate is kept when it is transcoded (Encore's quality presets name it: "VBR 2 Pass", "CBR 1
/// Pass").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TranscodeMode {
    /// Variable, in one pass: the rate averages the target, up to the maximum.
    #[default]
    Vbr,
    /// Variable, in two passes: a first pass measures the pictures, the second shares the bits by what it measured
    /// (a hard scene gets more, an easy one fewer; it takes twice as long).
    Vbr2Pass,
    /// Constant: the target is also the maximum.
    Cbr,
}

impl TranscodeMode {
    /// Every choice.
    pub const ALL: [TranscodeMode; 3] = [
        TranscodeMode::Vbr,
        TranscodeMode::Vbr2Pass,
        TranscodeMode::Cbr,
    ];

    /// The name in command parameters.
    pub fn as_str(self) -> &'static str {
        match self {
            TranscodeMode::Vbr => "vbr",
            TranscodeMode::Vbr2Pass => "vbr2Pass",
            TranscodeMode::Cbr => "cbr",
        }
    }

    /// Parses a command parameter.
    pub fn parse(text: &str) -> Option<TranscodeMode> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == text)
    }

    /// One-pass VBR (nothing to save).
    pub fn is_default(&self) -> bool {
        *self == TranscodeMode::Vbr
    }
}

/// Files a video was transcoded to elsewhere (or by an earlier build whose source is gone), pointed at with
/// Encore's Locate Transcoded File.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocatedTranscode {
    /// The video (for a DVD, MPEG-2 the disc takes as it is).
    pub video: String,
    /// Its sound (AC-3, WAV …), which the timelines that play the video without audio tracks of their own take as
    /// their soundtrack. `None`: the video's own sound, if it has any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<String>,
}

impl Asset {
    /// The transcoded files located for a disc of `kind`.
    #[must_use]
    pub fn located(&self, kind: DiscKind) -> Option<&LocatedTranscode> {
        match kind {
            DiscKind::Dvd => self.located_dvd.as_ref(),
            DiscKind::BluRay => self.located_bluray.as_ref(),
        }
    }

    /// The transcoded files located for a disc of `kind`, to change.
    pub fn located_mut(&mut self, kind: DiscKind) -> &mut Option<LocatedTranscode> {
        match kind {
            DiscKind::Dvd => &mut self.located_dvd,
            DiscKind::BluRay => &mut self.located_bluray,
        }
    }
}

/// The lowest video bit rate an asset's transcode setting takes, kbit/s.
pub const MIN_TRANSCODE_KBPS: u32 = 1_000;
/// The highest video bit rate an asset's transcode setting takes, kbit/s (a Blu-ray's video; a DVD's stops at
/// what its multiplex leaves the video).
pub const MAX_TRANSCODE_KBPS: u32 = 40_000;

/// One subtitle (a cue) edited in the project: shown from `start` until `end`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleCue {
    /// First tick at which it is shown.
    pub start: Tick,
    /// First tick at which it is no longer shown.
    pub end: Tick,
    /// The text, one line per line of the subtitle.
    pub text: String,
    /// The subtitle's own colour group, stroke and place (Encore's subtitle clip properties).
    #[serde(default, flatten)]
    pub look: CueLook,
    /// The picture this subtitle shows instead of text (one read from an image script or a FAB image script);
    /// `None` for a text subtitle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<CueImage>,
}

/// A subtitle that is a picture (Encore's Timeline ▸ Import Subtitles ▸ Image Script / FAB Image Script): shown as
/// it is drawn, in the subtitle colours its own colours are mapped to. Its text cannot be edited, as in Encore.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CueImage {
    /// The picture file (JPG, GIF, PNG, TIF or BMP).
    pub path: String,
    /// Where it stands: left, top, right and bottom in the frame's pixels. The picture's top left corner is put
    /// at the left top; what runs past the right or the bottom is cut.
    pub area: [u16; 4],
    /// Which of its colours are the background, the fill and the outline.
    pub colors: ImageCueColors,
}

/// Encore's Map Colors for picture subtitles: the picture's colour taken as the background (transparent), as the
/// fill (Color 1) and as the outline (Color 2). Any other colour of the picture is transparent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageCueColors {
    /// The colour shown transparent.
    pub background: [u8; 3],
    /// The colour drawn in the colour group's fill.
    pub fill: [u8; 3],
    /// The colour drawn in the colour group's stroke.
    pub outline: [u8; 3],
}

/// How one subtitle is drawn where it differs from its track: Encore's Highlight (colour group), Stroke and
/// Alignment of a subtitle clip. `None` takes the track's group, the medium stroke and the bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CueLook {
    /// The colour group (from 0) of the timeline colour set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u8>,
    /// The outline around the letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<crate::SlideStroke>,
    /// Where it sits from the top (0) to the bottom (100), in percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<u8>,
    /// Which side its lines are set to (Encore: the paragraph alignment of the subtitle's text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justify: Option<SubtitleJustify>,
}

/// The side a subtitle's lines are set to, inside the title-safe width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubtitleJustify {
    /// From the left edge of the title-safe area (Encore's default for a new subtitle).
    Left,
    /// Centred (DiscCraft's default, as subtitle files are usually shown).
    #[default]
    Center,
    /// To the right edge of the title-safe area.
    Right,
}

impl SubtitleJustify {
    /// Every choice, left to right.
    pub const ALL: [SubtitleJustify; 3] = [
        SubtitleJustify::Left,
        SubtitleJustify::Center,
        SubtitleJustify::Right,
    ];

    /// The name in command parameters.
    pub fn as_str(self) -> &'static str {
        match self {
            SubtitleJustify::Left => "left",
            SubtitleJustify::Center => "center",
            SubtitleJustify::Right => "right",
        }
    }

    /// Parses a command parameter.
    pub fn parse(text: &str) -> Option<SubtitleJustify> {
        Self::ALL.into_iter().find(|side| side.as_str() == text)
    }
}

impl CueLook {
    /// Whether the values are ones a subtitle can have (a group of the set, at most 100 percent).
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.group
            .is_none_or(|group| group < SubtitleColorSet::GROUPS)
            && self.align.is_none_or(|align| align <= 100)
    }

    /// The outline's width in pixels (the medium stroke unless the subtitle has its own).
    #[must_use]
    pub fn outline(&self) -> u8 {
        self.stroke.unwrap_or_default().pixels()
    }

    /// The place from the top in percent (the bottom unless the subtitle has its own).
    #[must_use]
    pub fn vertical(&self) -> u8 {
        self.align.unwrap_or(100).min(100)
    }
}

/// The most cues a subtitle asset keeps in the project.
pub const MAX_SUBTITLE_CUES: usize = 20_000;

/// Timeline chapter marker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chapter {
    /// Chapter start time.
    #[serde(default)]
    pub time: Tick,
    /// Chapter name.
    #[serde(default)]
    pub name: String,
    /// Poster frame (Encore): the frame that stands for the chapter in thumbnails. `None` uses the chapter's
    /// own frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster: Option<Tick>,
}

/// Audio track reference.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTrack {
    /// Referenced asset.
    pub asset: AssetId,
    /// Language code.
    #[serde(default)]
    pub language: String,
    /// Which sound stream of the file the track plays (M6.418): 0 the first; a file with several (the languages of
    /// an MKV, a camcorder's second stereo pair) can give one track each.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub stream: u32,
    /// Where the sound starts on the timeline, in frames of the disc's standard rate (Encore: an audio clip moved
    /// along its track). The track is silent before it.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub start: u32,
    /// How much of the file's head the clip leaves out, in frames of the disc's standard rate (Encore: an audio
    /// clip's in point trimmed).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub trim_start: u32,
    /// The frame of the file (of the disc's standard rate) the clip ends in front of (its out point trimmed);
    /// `None` plays to the end of the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim_end: Option<u32>,
    /// The clips after the first on this track (Encore: several audio clips on one track), in any order; the
    /// fields above are the first clip's. The clips of a track do not overlap ([`AudioTrack::clips`] gives them
    /// in the order they sound).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<AudioClip>,
}

/// One clip of an audio track: a part of a sound file at a place on the timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioClip {
    /// The sound file.
    pub asset: AssetId,
    /// Where the clip starts on the timeline, in frames of the disc's standard rate.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub start: u32,
    /// How much of the file's head the clip leaves out, frames.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub trim_start: u32,
    /// The frame of the file the clip ends in front of; `None` plays to the end of the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim_end: Option<u32>,
}

/// The most clips on one audio track.
pub const MAX_AUDIO_CLIPS: usize = 99;

/// The most audio tracks of a timeline, on a DVD and on a Blu-ray (a DVD's title carries no more streams).
pub const MAX_AUDIO_TRACKS: usize = 8;

impl AudioTrack {
    /// A track of `asset`: the whole file from the start of the timeline, with no language.
    #[must_use]
    pub fn of(asset: AssetId) -> Self {
        Self {
            asset,
            language: String::new(),
            stream: 0,
            start: 0,
            trim_start: 0,
            trim_end: None,
            more: Vec::new(),
        }
    }

    /// Whether the track is one clip, the whole file from the start of the timeline: neither moved nor trimmed
    /// (a file that a disc carries as it is can then go on it so).
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.start == 0 && self.trim_start == 0 && self.trim_end.is_none() && self.more.is_empty()
    }

    /// The first clip: the track's own fields.
    #[must_use]
    pub fn first_clip(&self) -> AudioClip {
        AudioClip {
            asset: self.asset,
            start: self.start,
            trim_start: self.trim_start,
            trim_end: self.trim_end,
        }
    }

    /// Every clip of the track with its number (0 the first clip, `n` the clip `more[n - 1]`), in the order
    /// they start on the timeline.
    #[must_use]
    pub fn clips(&self) -> Vec<(usize, AudioClip)> {
        let mut clips: Vec<(usize, AudioClip)> = std::iter::once(self.first_clip())
            .chain(self.more.iter().copied())
            .enumerate()
            .collect();
        clips.sort_by_key(|(number, clip)| (clip.start, *number));
        clips
    }

    /// Clip `number` (see [`AudioTrack::clips`]).
    #[must_use]
    pub fn clip(&self, number: usize) -> Option<AudioClip> {
        match number.checked_sub(1) {
            None => Some(self.first_clip()),
            Some(index) => self.more.get(index).copied(),
        }
    }

    /// Puts `clip` in the place of clip `number`; `false` when there is no such clip.
    pub fn set_clip(&mut self, number: usize, clip: AudioClip) -> bool {
        match number.checked_sub(1) {
            None => {
                self.asset = clip.asset;
                self.start = clip.start;
                self.trim_start = clip.trim_start;
                self.trim_end = clip.trim_end;
                true
            }
            Some(index) => match self.more.get_mut(index) {
                Some(slot) => {
                    *slot = clip;
                    true
                }
                None => false,
            },
        }
    }

    /// Takes clip `number` off the track; the second clip becomes the first when the first goes. `false` when
    /// there is no such clip or it is the track's only one.
    pub fn remove_clip(&mut self, number: usize) -> bool {
        match number.checked_sub(1) {
            None => {
                if self.more.is_empty() {
                    return false;
                }
                let next = self.more.remove(0);
                let _ = self.set_clip(0, next);
                true
            }
            Some(index) if index < self.more.len() => {
                let _ = self.more.remove(index);
                true
            }
            Some(_) => false,
        }
    }

    /// Every sound file the track uses.
    pub fn assets(&self) -> impl Iterator<Item = AssetId> + '_ {
        std::iter::once(self.asset).chain(self.more.iter().map(|clip| clip.asset))
    }

    /// Whether the clip's in or out point is trimmed.
    #[must_use]
    pub fn is_trimmed(&self) -> bool {
        self.trim_start > 0 || self.trim_end.is_some()
    }
}

/// For `skip_serializing_if`: a field left out of the file at its default of 0.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

/// Subtitle track reference.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleTrack {
    /// Referenced asset.
    pub asset: AssetId,
    /// M6.834: which of the subtitle streams in the asset's file (a VobSub can hold several languages), from 0 in the
    /// file's order.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub stream: u8,
    /// Language code.
    #[serde(default)]
    pub language: String,
    /// The colour group (from 0) of the timeline colour set that the track's subtitles use.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub group: u8,
    /// M6.820: the stretches of the file the timeline shows and how far each has moved, after the timeline's clips
    /// were trimmed, taken off or moved; empty: the whole file at its own times. Read through
    /// [`SubtitleTrack::on_timeline`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<crate::SubtitleSpan>,
}

/// One colour of a subtitle: its RGB value and its opacity in percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleColor {
    /// Red, green, blue.
    pub rgb: [u8; 3],
    /// Opacity, 0 to 100 percent.
    pub opacity: u8,
}

/// One colour group of a timeline colour set: the letters and their stroke.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleGroup {
    /// The letters.
    pub fill: SubtitleColor,
    /// The outline around them.
    pub stroke: SubtitleColor,
    /// The colour of the half-covered pixels at the letters' edges (Encore's Anti-alias); `None` makes it from the
    /// fill and the stroke, as Encore's "Create anti-alias color from fill and stroke" does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub antialias: Option<SubtitleColor>,
}

impl SubtitleGroup {
    /// The anti-alias colour: the group's own, or halfway between the fill and the stroke (Encore's default
    /// set has it there: fill 234 and stroke 16 give 125).
    #[must_use]
    pub fn antialias_color(&self) -> SubtitleColor {
        self.antialias.unwrap_or_else(|| {
            let mid =
                |a: u8, b: u8| u8::try_from((u16::from(a) + u16::from(b)) / 2).unwrap_or(u8::MAX);
            let [fr, fg, fb] = self.fill.rgb;
            let [sr, sg, sb] = self.stroke.rgb;
            SubtitleColor {
                rgb: [mid(fr, sr), mid(fg, sg), mid(fb, sb)],
                opacity: mid(self.fill.opacity, self.stroke.opacity),
            }
        })
    }
}

/// A timeline colour set (Encore's Timeline Color Set): three colour groups; each subtitle uses one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleColorSet {
    /// Groups 1 to 3.
    pub groups: [SubtitleGroup; 3],
}

impl Default for SubtitleColorSet {
    /// Encore CS6's "Timeline Default" set, as its Timeline Color Set dialog shows it: pale yellow, pale pink and
    /// pale blue letters, each with a near-black stroke, all fully opaque (colours read from the dialog's swatches).
    fn default() -> Self {
        let group = |rgb: [u8; 3]| SubtitleGroup {
            fill: SubtitleColor { rgb, opacity: 100 },
            stroke: SubtitleColor {
                rgb: [16, 16, 16],
                opacity: 100,
            },
            antialias: None,
        };
        Self {
            groups: [
                group([234, 234, 176]),
                group([234, 199, 234]),
                group([196, 196, 233]),
            ],
        }
    }
}

impl SubtitleColorSet {
    /// How many groups a set has.
    pub const GROUPS: u8 = 3;

    /// The group numbered `index` from 0 (a number past the last counts as the first).
    #[must_use]
    pub fn group(&self, index: u8) -> SubtitleGroup {
        let [first, second, third] = self.groups;
        match index {
            1 => second,
            2 => third,
            _ => first,
        }
    }
}

fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

impl Project {
    /// Sets the pixel aspect ratio an asset's pictures are taken to have; `None`: the file's own.
    ///
    /// # Errors
    ///
    /// When the asset does not exist, or the ratio is not between 1:10 and 10:1 in numbers up to 10000.
    pub fn set_asset_pixel_aspect(
        &mut self,
        id: AssetId,
        aspect: Option<(u32, u32)>,
    ) -> Result<(), ProjectError> {
        if let Some((width, height)) = aspect {
            let sane = (1..=10_000).contains(&width)
                && (1..=10_000).contains(&height)
                && width <= height.saturating_mul(10)
                && height <= width.saturating_mul(10);
            if !sane {
                return Err(ProjectError::Invalid(
                    "the pixel aspect ratio must be between 1:10 and 10:1".to_string(),
                ));
            }
        }
        let asset = self
            .assets
            .get_mut(&id)
            .ok_or_else(|| ProjectError::Invalid("asset does not exist".to_string()))?;
        asset.pixel_aspect = aspect;
        Ok(())
    }

    /// The files whose pictures have a pixel aspect ratio of the project's choosing, for the media reader
    /// (`disccraft_transcode::set_pixel_aspects`).
    #[must_use]
    pub fn pixel_aspects(&self) -> Vec<(std::path::PathBuf, (u32, u32))> {
        self.assets
            .values()
            .filter_map(|asset| Some((asset.media_file().into_owned(), asset.pixel_aspect?)))
            .collect()
    }

    /// The Blu-ray format the titles of video asset `asset` are made in: on an HD Blu-ray its own HD format
    /// (Encore's Transcode Settings ▸ Blu-ray ▸ Codec / Dimensions / Frame Rate), else the project's ("Use Project
    /// Settings"); on an SD Blu-ray (or a DVD) the project's.
    #[must_use]
    pub fn asset_bd_video(&self, asset: AssetId) -> BdVideo {
        let project = self.settings.bd_video;
        if project.hd().is_none() {
            return project;
        }
        self.assets
            .get(&asset)
            .and_then(|found| found.bluray_video)
            .filter(|video| video.hd().is_some())
            .unwrap_or(project)
    }

    /// The Blu-ray format timeline `timeline`'s title is made in: its video's ([`Project::asset_bd_video`]).
    #[must_use]
    pub fn title_bd_video(&self, timeline: &Timeline) -> BdVideo {
        self.asset_bd_video(timeline.video)
    }

    /// The codec choice the titles of video asset `asset` are made with: on an HD Blu-ray its own (Encore's
    /// Transcode Settings ▸ Blu-ray ▸ Codec, M10.39), else the project's.
    #[must_use]
    pub fn asset_bd_codec(&self, asset: AssetId) -> BdCodec {
        let project = self.settings.bd_codec;
        if self.settings.bd_video.hd().is_none() {
            return project;
        }
        self.assets
            .get(&asset)
            .and_then(|found| found.bluray_codec)
            .unwrap_or(project)
    }

    /// Whether the titles of video asset `asset` are coded as MPEG-2 (else H.264): its codec
    /// ([`Project::asset_bd_codec`]) for its format ([`Project::asset_bd_video`]).
    #[must_use]
    pub fn asset_bd_mpeg2(&self, asset: AssetId) -> bool {
        self.asset_bd_codec(asset).mpeg2(self.asset_bd_video(asset))
    }

    /// The codec choice timeline `timeline`'s title is made with: its video's ([`Project::asset_bd_codec`]).
    #[must_use]
    pub fn title_bd_codec(&self, timeline: &Timeline) -> BdCodec {
        self.asset_bd_codec(timeline.video)
    }

    /// Sets the video bit rate (kbit/s) an asset is transcoded at; `None`: automatic.
    ///
    /// # Errors
    ///
    /// When the asset does not exist, or the rate is outside [`MIN_TRANSCODE_KBPS`]..=[`MAX_TRANSCODE_KBPS`].
    pub fn set_asset_transcode(
        &mut self,
        id: AssetId,
        kbps: Option<u32>,
    ) -> Result<(), ProjectError> {
        if kbps.is_some_and(|kbps| !(MIN_TRANSCODE_KBPS..=MAX_TRANSCODE_KBPS).contains(&kbps)) {
            return Err(ProjectError::Invalid(format!(
                "the bit rate must be between {MIN_TRANSCODE_KBPS} and {MAX_TRANSCODE_KBPS} kbit/s"
            )));
        }
        let asset = self
            .assets
            .get_mut(&id)
            .ok_or_else(|| ProjectError::Invalid("asset does not exist".to_string()))?;
        asset.transcode_kbps = kbps;
        Ok(())
    }

    /// Chooses the composition an EffectCraft project asset shows (`None`: the project's active one).
    pub fn set_asset_composition(
        &mut self,
        id: AssetId,
        composition: Option<String>,
    ) -> Result<(), ProjectError> {
        let asset = self
            .assets
            .get_mut(&id)
            .ok_or_else(|| ProjectError::Invalid("asset does not exist".to_string()))?;
        asset.composition = composition
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());
        Ok(())
    }

    /// The colour set of a timeline's subtitles: its own, or the default.
    #[must_use]
    pub fn timeline_subtitle_colors(&self, id: TimelineId) -> SubtitleColorSet {
        self.timeline(id)
            .and_then(|timeline| timeline.subtitle_colors)
            .unwrap_or_default()
    }

    /// Gives a timeline its own colour set (`None`: back to the default).
    pub fn set_timeline_subtitle_colors(
        &mut self,
        id: TimelineId,
        colors: Option<SubtitleColorSet>,
    ) -> Result<(), ProjectError> {
        if let Some(set) = &colors
            && set.groups.iter().any(|group| {
                group.fill.opacity > 100
                    || group.stroke.opacity > 100
                    || group.antialias.is_some_and(|color| color.opacity > 100)
            })
        {
            return Err(ProjectError::Invalid(
                "opacity is 0 to 100 percent".to_string(),
            ));
        }
        let timeline = self
            .timelines
            .get_mut(&id)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;
        timeline.subtitle_colors = colors.filter(|set| *set != SubtitleColorSet::default());
        Ok(())
    }

    /// The colour group (from 0) a subtitle track's subtitles use.
    pub fn set_subtitle_track_group(
        &mut self,
        id: TimelineId,
        track: usize,
        group: u8,
    ) -> Result<(), ProjectError> {
        if group >= SubtitleColorSet::GROUPS {
            return Err(ProjectError::Invalid(
                "a colour set has three groups".to_string(),
            ));
        }
        let track = self
            .timelines
            .get_mut(&id)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?
            .subtitles
            .get_mut(track)
            .ok_or_else(|| ProjectError::Invalid("subtitle track does not exist".to_string()))?;
        track.group = group;
        Ok(())
    }
}

/// The part of a video clip that plays, in frames of its file (Encore: a clip's trimmed in and out points, which
/// fall on GOP starts). The default is the whole clip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipTrim {
    /// The first frame that plays.
    #[serde(default)]
    pub start: u32,
    /// The frame after the last that plays; `None` plays to the end of the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<u32>,
}

/// The most video clips on one timeline.
pub const MAX_TIMELINE_CLIPS: usize = 99;

/// The video of an empty timeline (M6.579): no asset has id 0 (ids start at 1), so [`Timeline::videos`] leaves it
/// out and a check reports the timeline as empty.
pub const NO_VIDEO: AssetId = AssetId(0);

/// One authored title timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Timeline {
    /// Shared object id.
    pub id: TimelineId,
    /// Display name.
    pub name: String,
    /// Primary video asset.
    pub video: AssetId,
    /// The video clips after the first, each starting where the one before ends (Encore: more videos dropped on
    /// the video track are butted on to the end).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_video: Vec<AssetId>,
    /// How each video clip is trimmed, by clip (0 = the first); clips past the end of the list are whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub video_trims: Vec<ClipTrim>,
    /// The empty stretch in front of each video clip, by clip, in frames of the disc's standard (Encore: a clip
    /// moved along the track leaves a gap, which plays black); clips past the end of the list have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub video_gaps: Vec<u32>,
    /// Audio tracks.
    #[serde(default)]
    pub audio: Vec<AudioTrack>,
    /// Subtitle tracks.
    #[serde(default)]
    pub subtitles: Vec<SubtitleTrack>,
    /// Chapters, ascending, first at zero.
    #[serde(default)]
    pub chapters: Vec<Chapter>,
    /// Action at timeline end.
    #[serde(default)]
    pub end_action: Link,
    /// Menu remote target.
    #[serde(default)]
    pub menu_remote: Link,
    /// Encore's timeline "Set Pop-up Menu" (M6.579): the Blu-ray pop-up menu the remote's Pop-up Menu key opens
    /// over this title (a menu set as a Blu-ray pop-up menu). Not set: the remote menu when that is a pop-up menu
    /// (the rule before), else no pop-up ([`Project::timeline_popup`]).
    #[serde(default, skip_serializing_if = "Link::is_not_set")]
    pub popup_menu: Link,
    /// The timeline's own colour set for its subtitles (`None`: the default set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_colors: Option<SubtitleColorSet>,
    /// Optional override link.
    #[serde(default)]
    pub override_link: Option<Link>,
    /// Free description (kept in the project only).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Remote operations prohibited while the timeline plays (DVD).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prohibited_ops: Vec<crate::UserOp>,
    /// 16:9 (anamorphic) instead of 4:3 for this timeline (Encore's timeline aspect). A timeline made by a command
    /// takes its video's aspect; `None` follows the disc.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub widescreen: Option<bool>,
    /// The title's own parental level (M6.363): `None` the disc's, `Some(0)` none, `Some(1..=8)` that level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parental_level: Option<u8>,
    /// What plays in the title's place for a player below its parental level that is not raised (a parental
    /// block, M6.363); not set: the player stops.
    #[serde(default, skip_serializing_if = "Link::is_not_set")]
    pub parental_alternative: Link,
    /// M13.17: chapters that a player below a parental level plays another video in place of (a DVD parental
    /// block: the title as one PGC for each range of levels).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parental_chapters: Vec<ParentalChapter>,
}

/// A chapter of a timeline with another video for players below a parental level (M13.17, a DVD parental block).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParentalChapter {
    /// The chapter (0 = the first).
    pub chapter: usize,
    /// The level the chapter is for (2 to 8): a player set below it plays `alternative` instead.
    pub level: u8,
    /// The video played in its place, whole, with its own sound.
    pub alternative: AssetId,
}

/// The most chapters with a parental alternative in one timeline.
pub const MAX_PARENTAL_CHAPTERS: usize = 8;

/// The age a Blu-ray player's parental setting (PSR13, in years; 255: none set) must reach for a title of parental
/// level `level` (M6.543). The project's levels are a DVD's 1 to 8; DiscCraft gives each the age of the US film
/// rating the DVD levels are usually taken for (3 PG, 4 PG-13, 6 R, 7 NC-17) and fills the others between: 1 all
/// ages (0), 2 six, 3 ten, 4 thirteen, 5 fifteen, 6 seventeen, 7 eighteen, 8 twenty-one. `None` for no level (0) or
/// one outside 1 to 8.
#[must_use]
pub fn bd_parental_age(level: u8) -> Option<u8> {
    [0, 6, 10, 13, 15, 17, 18, 21]
        .get(usize::from(level.checked_sub(1)?))
        .copied()
}

/// One version of a title with parental chapters (M13.17): the parental levels it is for and which of the
/// timeline's [`ParentalChapter`]s it plays the alternative of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentalVariant {
    /// The lowest and the highest player level it is for.
    pub levels: (u8, u8),
    /// For each of the timeline's parental chapters, in their order, whether it plays the alternative.
    pub replaced: Vec<bool>,
}

impl ParentalVariant {
    /// Its parental ID field (M13.16): bit `l - 1` for each level `l` it is for.
    #[must_use]
    pub fn parental_id(&self) -> u16 {
        (self.levels.0..=self.levels.1).fold(0u16, |id, level| {
            id | 1u16
                .checked_shl(u32::from(level.saturating_sub(1)))
                .unwrap_or(0)
        })
    }
}

impl Timeline {
    /// The versions of the title its parental chapters make (M13.17), from the one for the highest levels (every
    /// chapter as it is) down; empty without parental chapters. With chapters for levels L1 > L2 > …, the versions are
    /// for levels L1 to 8, L2 to L1 − 1, …, and 1 to the lowest − 1, each playing the alternatives of the chapters
    /// above its levels.
    #[must_use]
    pub fn parental_variants(&self) -> Vec<ParentalVariant> {
        let mut levels: Vec<u8> = self
            .parental_chapters
            .iter()
            .map(|chapter| chapter.level)
            .filter(|level| (2..=8).contains(level))
            .collect();
        if levels.is_empty() {
            return Vec::new();
        }
        levels.sort_unstable_by(|a, b| b.cmp(a));
        levels.dedup();
        let mut variants = Vec::with_capacity(levels.len() + 1);
        let mut top = 8u8;
        for level in levels.iter().copied().chain(std::iter::once(1)) {
            let range = if level == 1 { (1, top) } else { (level, top) };
            variants.push(ParentalVariant {
                levels: range,
                replaced: self
                    .parental_chapters
                    .iter()
                    .map(|chapter| chapter.level > range.1)
                    .collect(),
            });
            top = level.saturating_sub(1);
            if top == 0 {
                break;
            }
        }
        variants
    }

    /// The parental level the title asks (1 to 8), its own or the disc's `disc`; `None` when it asks none.
    pub fn effective_parental_level(&self, disc: u8) -> Option<u8> {
        Some(self.parental_level.unwrap_or(disc)).filter(|level| (1..=8).contains(level))
    }

    /// How clip `clip` (0 = the first) is trimmed.
    pub fn video_trim(&self, clip: usize) -> ClipTrim {
        self.video_trims.get(clip).copied().unwrap_or_default()
    }

    /// M6.990: how many of the clips from `clip` on are one part of one file, each going on from the frame the one before
    /// it ends on without a gap between them (a clip cut in two, and the two side by side), and what that part is.
    pub fn video_stretch(&self, clip: usize) -> (usize, ClipTrim) {
        let mut trim = self.video_trim(clip);
        let videos = self.videos();
        let video = videos.get(clip);
        let next = videos.iter().enumerate().skip(clip).skip(1);
        let mut count = 1;
        for (next, _) in next.take_while(|(_, next)| Some(*next) == video) {
            let follows = self.video_trim(next);
            if trim.end != Some(follows.start) || self.video_gap(next) > 0 {
                break;
            }
            trim.end = follows.end;
            count += 1;
        }
        (count, trim)
    }

    /// The frames of empty track in front of clip `clip` (0 = the first).
    pub fn video_gap(&self, clip: usize) -> u32 {
        self.video_gaps.get(clip).copied().unwrap_or(0)
    }

    /// Whether any clip has an empty stretch in front of it.
    pub fn has_video_gaps(&self) -> bool {
        self.video_gaps.iter().any(|gap| *gap > 0)
    }

    /// The video clips in playing order: the first and the ones butted on to it (none on an empty timeline).
    pub fn videos(&self) -> Vec<AssetId> {
        std::iter::once(self.video)
            .filter(|video| *video != NO_VIDEO)
            .chain(self.more_video.iter().copied())
            .collect()
    }

    /// Whether the timeline has no video yet (M6.579: Encore's New Timeline with nothing selected; the first video
    /// dropped on it becomes its first clip).
    pub fn is_empty(&self) -> bool {
        self.video == NO_VIDEO
    }

    /// Whether this timeline is 16:9: its own choice, else the disc's.
    pub fn wide(&self, settings: &DiscSettings) -> bool {
        self.widescreen.unwrap_or(settings.widescreen)
    }
}

pub use crate::menu::Menu;

/// Complete project document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    /// Disc settings.
    #[serde(default)]
    pub settings: DiscSettings,
    /// Assets by id.
    #[serde(default)]
    pub assets: BTreeMap<AssetId, Asset>,
    /// Timelines by id.
    #[serde(default)]
    pub timelines: BTreeMap<TimelineId, Timeline>,
    /// Menus by id.
    #[serde(default)]
    pub menus: BTreeMap<MenuId, Menu>,
    /// Next shared id.
    /// Slideshows (still images played as a title).
    #[serde(default)]
    pub slideshows: BTreeMap<u64, crate::lists::Slideshow>,
    /// Playlists (timelines played in sequence).
    #[serde(default)]
    pub playlists: BTreeMap<u64, crate::lists::Playlist>,
    /// Chapter playlists (the chapters of one timeline in any order).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub chapter_playlists: BTreeMap<u64, crate::chapter_playlist::ChapterPlaylist>,
    /// Folders of the Project panel.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub folders: BTreeMap<u64, crate::folder::Folder>,
    /// Which folder each item sits in (item id → folder id); items not listed are at the root.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub placements: BTreeMap<u64, u64>,
    /// Where the Flowchart panel draws the nodes that were moved by hand (item id, [`FLOWCHART_DISC`] for the
    /// disc → the node's top-left). Nodes not listed are laid out automatically.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub flowchart: BTreeMap<u64, FlowPoint>,
    /// The project's named subtitle colour sets (Encore: the colour sets made with New in the Timeline Color Set
    /// dialog), by name. A timeline or a slideshow takes a copy of one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub subtitle_color_sets: BTreeMap<String, SubtitleColorSet>,
    /// The project's named menu colour sets (Encore: the sets made with New in the Menu Color Set dialog), by
    /// name. A menu takes a copy of one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub menu_color_sets: BTreeMap<String, crate::ColorSet>,
    #[serde(default = "default_next_id")]
    pub next_id: u64,
    /// Whether the clips without an out point are as long as their files with the last pictures of an MP4 that holds
    /// them back counted (M6.827). A project file from before does not say so, and what is behind such a clip keeps
    /// its place when it is opened.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub counts_last_pictures: bool,
    /// Whether the clips of AVI and Ogg files end with their picture (M6.859). In a project file from before, which does
    /// not say so, they go on for as long as the file's sound, and what is behind them moves up when it is opened.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ends_with_pictures: bool,
    /// The files that were gone when the project was opened in another folder than it was saved in, neither where they
    /// were nor beside it as they were (M6.967): their paths, and where they stood from the project's folder. A save
    /// writes those places again ([`crate::save`]), so that the files are found once they are brought along. In the
    /// autosaved copy too, not in a project file.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lost_places: BTreeMap<String, String>,
    /// The language of the words DiscCraft makes up for the project (default names, a chapter index's Previous /
    /// Next, a menu's PSD layers): the display language, which the session sets (M6.433). Not saved.
    #[serde(skip)]
    pub words: crate::Words,
}

/// The most named colour sets a project keeps.
pub const MAX_COLOR_SETS: usize = 64;
/// The longest name of a colour set, in characters.
pub const MAX_COLOR_SET_NAME: usize = 64;

impl Project {
    /// Keeps `set` in the project under `name` (replacing a set of that name).
    pub fn save_subtitle_color_set(
        &mut self,
        name: &str,
        set: SubtitleColorSet,
    ) -> Result<(), ProjectError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_COLOR_SET_NAME {
            return Err(ProjectError::Invalid(
                "a colour set needs a name of at most 64 characters".to_string(),
            ));
        }
        if !self.subtitle_color_sets.contains_key(name)
            && self.subtitle_color_sets.len() >= MAX_COLOR_SETS
        {
            return Err(ProjectError::Invalid(
                "the project has too many colour sets".to_string(),
            ));
        }
        let _ = self.subtitle_color_sets.insert(name.to_owned(), set);
        Ok(())
    }

    /// Keeps the menu colour set `set` in the project under `name` (replacing a set of that name).
    pub fn save_menu_color_set(
        &mut self,
        name: &str,
        set: crate::ColorSet,
    ) -> Result<(), ProjectError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_COLOR_SET_NAME {
            return Err(ProjectError::Invalid(
                "a colour set needs a name of at most 64 characters".to_string(),
            ));
        }
        if !set.is_valid() {
            return Err(ProjectError::Invalid(
                "every opacity must be 0 to 100".to_string(),
            ));
        }
        if !self.menu_color_sets.contains_key(name) && self.menu_color_sets.len() >= MAX_COLOR_SETS
        {
            return Err(ProjectError::Invalid(
                "the project has too many colour sets".to_string(),
            ));
        }
        let _ = self.menu_color_sets.insert(name.to_owned(), set);
        Ok(())
    }

    /// Takes the named menu colour set out of the project (the menus that took a copy keep their colours).
    pub fn remove_menu_color_set(&mut self, name: &str) -> Result<(), ProjectError> {
        self.menu_color_sets
            .remove(name.trim())
            .map(|_| ())
            .ok_or_else(|| ProjectError::Invalid(format!("there is no colour set \"{name}\"")))
    }

    /// Takes the named colour set out of the project (the timelines that took a copy keep their colours).
    pub fn remove_subtitle_color_set(&mut self, name: &str) -> Result<(), ProjectError> {
        self.subtitle_color_sets
            .remove(name.trim())
            .map(|_| ())
            .ok_or_else(|| ProjectError::Invalid(format!("there is no colour set \"{name}\"")))
    }
}

impl Default for Project {
    fn default() -> Self {
        Self {
            settings: DiscSettings::default(),
            assets: BTreeMap::new(),
            timelines: BTreeMap::new(),
            menus: BTreeMap::new(),
            slideshows: BTreeMap::new(),
            playlists: BTreeMap::new(),
            chapter_playlists: BTreeMap::new(),
            folders: BTreeMap::new(),
            placements: BTreeMap::new(),
            subtitle_color_sets: BTreeMap::new(),
            menu_color_sets: BTreeMap::new(),
            flowchart: BTreeMap::new(),
            next_id: 1,
            counts_last_pictures: true,
            ends_with_pictures: true,
            lost_places: BTreeMap::new(),
            words: crate::Words::default(),
        }
    }
}

fn default_next_id() -> u64 {
    1
}

/// A manual layer break: the time of a timeline where layer 1 begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerBreakPoint {
    /// The timeline.
    pub timeline: TimelineId,
    /// The time in the timeline (the build takes the frame nearest to it).
    pub time: Tick,
}

/// The key of the disc node (First Play / Title button) in [`Project::flowchart`]; item ids start at 1.
pub const FLOWCHART_DISC: u64 = 0;
/// The largest coordinate of a moved flowchart node, in points.
pub const FLOWCHART_LIMIT: i32 = 100_000;

/// A moved flowchart node's top-left, in points from the top-left of the flowchart (0 to [`FLOWCHART_LIMIT`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowPoint {
    pub x: i32,
    pub y: i32,
}

impl Project {
    /// Whether `id` names a node of the flowchart: the disc ([`FLOWCHART_DISC`]), a menu, timeline, slideshow,
    /// playlist or chapter playlist.
    pub fn flowchart_node_exists(&self, id: u64) -> bool {
        id == FLOWCHART_DISC
            || self.menus.contains_key(&MenuId(id))
            || self.timelines.contains_key(&TimelineId(id))
            || self.slideshows.contains_key(&id)
            || self.playlists.contains_key(&id)
            || self.chapter_playlists.contains_key(&id)
    }
}

impl Project {
    /// Allocate the next shared object id.
    pub fn alloc_id(&mut self) -> Result<u64, ProjectError> {
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(ProjectError::IdOverflow)?;
        Ok(id)
    }

    /// Points an asset at another file (Encore's "Replace Asset" and "Locate Asset"): the links, name and
    /// description stay; the file must be the same kind of media. An asset found again is no longer offline.
    pub fn relink_asset(&mut self, id: AssetId, path: &Path) -> Result<(), ProjectError> {
        if !path.is_file() {
            return Err(ProjectError::Invalid(format!(
                "file does not exist: {}",
                path.display()
            )));
        }
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let asset = self
            .assets
            .get_mut(&id)
            .ok_or_else(|| ProjectError::Invalid("asset does not exist".to_string()))?;
        if !asset.kind.may_be(&absolute) {
            return Err(ProjectError::Invalid(
                "the new file must be the same kind of media".to_string(),
            ));
        }
        asset.path = absolute.to_string_lossy().into_owned();
        asset.offline = false;
        Ok(())
    }

    /// Add an asset from a filesystem path.
    pub fn add_asset(&mut self, path: &Path) -> Result<AssetId, ProjectError> {
        let id = crate::ids::AssetId(self.alloc_id()?);
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let path_string = absolute.to_string_lossy().into_owned();
        let name = absolute
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path_string.clone());
        // What the file is (its first bytes, else its name); an offline file by its name (M6.568).
        let kind = AssetKind::of_file(&absolute);
        let offline = !path.is_file();

        self.assets.insert(
            id,
            Asset {
                id,
                name,
                path: path_string,
                kind,
                offline,
                cues: None,
                composition: None,
                description: String::new(),
                transcode_kbps: None,
                pixel_aspect: None,
                located_dvd: None,
                located_bluray: None,
                ignore_alpha: false,
                transcode_mode: Default::default(),
                transcode_audio: Default::default(),
                transcode_preset: None,
                bluray_transcode: None,
                transcode_film: false,
                bluray_video: None,
                bluray_codec: None,
                transcode_quality: BEST_QUALITY,
                max_render_quality: true,
                frame_blend: false,
                menu_file: false,
            },
        );
        Ok(id)
    }

    /// Add a timeline referencing an existing video asset.
    /// Makes `timeline` the disc's first play when none is set yet, as Encore does for the first timeline
    /// brought into a project.
    pub fn adopt_first_play(&mut self, timeline: TimelineId) {
        if self.settings.first_play == Link::NotSet && self.timelines.contains_key(&timeline) {
            self.settings.first_play = Link::Timeline {
                id: timeline,
                chapter: 0,
            };
        }
    }

    /// Makes `menu` (its default button) the disc's title button when none is set yet, as Encore does for the
    /// first menu made in a project.
    pub fn adopt_title_remote(&mut self, menu: crate::ids::MenuId) {
        if self.settings.title_remote == Link::NotSet && self.menus.contains_key(&menu) {
            self.settings.title_remote = Link::Menu {
                id: menu,
                button: None,
            };
        }
    }

    /// Add an empty timeline (M6.579: Encore's New Timeline with no video selected): no video yet ([`NO_VIDEO`]),
    /// its first chapter at zero; named "Timeline n" unless `name` is given.
    pub fn add_empty_timeline(&mut self, name: Option<String>) -> Result<TimelineId, ProjectError> {
        let name =
            name.unwrap_or_else(|| self.words.timeline(self.timelines.len().saturating_add(1)));
        self.insert_timeline(NO_VIDEO, name)
    }

    pub fn add_timeline(
        &mut self,
        video: AssetId,
        name: Option<String>,
    ) -> Result<TimelineId, ProjectError> {
        if !self.assets.contains_key(&video) {
            return Err(ProjectError::Invalid(
                "video asset does not exist".to_string(),
            ));
        }

        let default_name = self
            .assets
            .get(&video)
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let name = name.unwrap_or(default_name);
        self.insert_timeline(video, name)
    }

    /// A new timeline of `video` (or [`NO_VIDEO`]) named `name`, its first chapter at zero.
    fn insert_timeline(
        &mut self,
        video: AssetId,
        name: String,
    ) -> Result<TimelineId, ProjectError> {
        let id = crate::ids::TimelineId(self.alloc_id()?);
        self.timelines.insert(
            id,
            Timeline {
                parental_level: None,
                parental_alternative: Link::NotSet,
                parental_chapters: Vec::new(),
                id,
                name,
                video,
                more_video: Vec::new(),
                video_gaps: Vec::new(),
                subtitle_colors: None,
                video_trims: Vec::new(),
                audio: Vec::new(),
                subtitles: Vec::new(),
                chapters: vec![Chapter {
                    time: Tick::ZERO,
                    name: "Chapter 1".to_string(),
                    poster: None,
                }],
                end_action: Link::NotSet,
                // Encore CS6: a new timeline's Menu Remote is "Return to Last Menu".
                menu_remote: Link::LastMenu,
                popup_menu: Link::NotSet,
                override_link: None,
                prohibited_ops: Vec::new(),
                description: String::new(),
                widescreen: None,
            },
        );
        Ok(id)
    }

    /// Add a chapter at a positive time, keeping ascending order.
    pub fn add_chapter(
        &mut self,
        tl: TimelineId,
        time: Tick,
        name: Option<String>,
    ) -> Result<usize, ProjectError> {
        let timeline = self
            .timelines
            .get_mut(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;

        if time <= Tick::ZERO {
            return Err(ProjectError::Invalid(
                "chapter time must be positive".to_string(),
            ));
        }
        if timeline.chapters.iter().any(|c| c.time == time) {
            return Err(ProjectError::Invalid(
                "chapter time already exists".to_string(),
            ));
        }

        let pos = timeline
            .chapters
            .iter()
            .position(|c| c.time > time)
            .unwrap_or(timeline.chapters.len());
        let name = name.unwrap_or_else(|| format!("Chapter {}", pos.saturating_add(1)));
        timeline.chapters.insert(
            pos,
            Chapter {
                time,
                name,
                poster: None,
            },
        );
        // The chapters from `pos` on are one later: what names them follows (M6.428).
        self.remap_chapters(tl, &|old| {
            Some(if old >= pos {
                old.saturating_add(1)
            } else {
                old
            })
        });
        Ok(pos)
    }

    /// Butts video `asset` on to the end of timeline `tl` (Encore: a video dropped on the video track goes to the
    /// end of the clips, wherever it is dropped) and puts a chapter at the join, `join` (the length of the clips
    /// so far), unless one is there already. Returns the index of the chapter at the join.
    pub fn append_timeline_video(
        &mut self,
        tl: TimelineId,
        asset: AssetId,
        join: Tick,
    ) -> Result<usize, ProjectError> {
        let is_video = self
            .assets
            .get(&asset)
            .is_some_and(|found| found.kind == AssetKind::Video);
        if !is_video {
            return Err(ProjectError::Invalid(
                "only a video asset goes on the video track".to_string(),
            ));
        }
        let timeline = self
            .timelines
            .get_mut(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;
        if join <= Tick::ZERO && timeline.video != NO_VIDEO {
            return Err(ProjectError::Invalid(
                "the clips before the new one have no length".to_string(),
            ));
        }
        if timeline.more_video.len() >= MAX_TIMELINE_CLIPS.saturating_sub(1) {
            return Err(ProjectError::Invalid(format!(
                "a timeline holds at most {MAX_TIMELINE_CLIPS} video clips"
            )));
        }
        // M6.579: on an empty timeline the video becomes its first clip, where its first chapter is.
        if timeline.video == NO_VIDEO {
            timeline.video = asset;
            return Ok(0);
        }
        timeline.more_video.push(asset);
        if let Some(index) = timeline.chapters.iter().position(|c| c.time == join) {
            return Ok(index);
        }
        self.add_chapter(tl, join, None)
    }

    /// Takes video clip `clip` (1 = the second; the first stays) off timeline `tl`. The clip plays from `start` for
    /// `duration`: its chapters go with it, and the clips and chapters after it move up by `duration`.
    pub fn remove_timeline_video(
        &mut self,
        tl: TimelineId,
        clip: usize,
        (start, duration): (Tick, Tick),
    ) -> Result<(), ProjectError> {
        let timeline = self
            .timelines
            .get_mut(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;
        if clip > timeline.more_video.len() {
            return Err(ProjectError::Invalid(
                "there is no such video clip to remove".to_string(),
            ));
        }
        match clip.checked_sub(1) {
            Some(index) => {
                let _ = timeline.more_video.remove(index);
            }
            // The first clip goes and the second takes its place; a timeline keeps at least one clip.
            None => {
                if timeline.more_video.is_empty() {
                    return Err(ProjectError::Invalid(
                        "a timeline's only video clip cannot be removed".to_string(),
                    ));
                }
                timeline.video = timeline.more_video.remove(0);
            }
        }
        if clip < timeline.video_trims.len() {
            let _ = timeline.video_trims.remove(clip);
        }
        // The empty stretch in front of the clip goes with it (the caller's range covers it).
        if clip < timeline.video_gaps.len() {
            let _ = timeline.video_gaps.remove(clip);
        }
        self.cut_timeline_range(tl, (start, duration), false)
    }

    /// Removes clip `clip` and leaves its place empty (Encore: Clear on a clip, as against Ripple Delete): the
    /// clips after it stay where they are, the one that followed getting `frames` more of empty track in front of
    /// it (the clip's length and the gap that was in front of it). The chapters inside `(start, duration)`, the
    /// time the clip and its gap took, go; the others stay. The last clip just goes: nothing follows it.
    pub fn clear_timeline_video(
        &mut self,
        tl: TimelineId,
        clip: usize,
        (start, duration): (Tick, Tick),
        frames: u32,
    ) -> Result<(), ProjectError> {
        let timeline = self
            .timelines
            .get(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;
        if clip >= timeline.more_video.len() {
            // The last clip (or none such): as a plain removal.
            return self.remove_timeline_video(tl, clip, (start, duration));
        }
        // Nothing moves: the range taken out is empty, so only the clip's own entries go.
        let end = Tick(start.0.saturating_add(duration.0));
        let inside: Vec<usize> = timeline
            .chapters
            .iter()
            .enumerate()
            .filter(|(at, chapter)| *at > 0 && chapter.time >= start && chapter.time < end)
            .map(|(at, _)| at)
            .collect();
        self.remove_timeline_video(tl, clip, (start, Tick(0)))?;
        for at in inside.into_iter().rev() {
            self.remove_chapter(tl, at)?;
        }
        self.map_moments(tl, &|time| (time < start || time >= end).then_some(time));
        let Some(timeline) = self.timelines.get_mut(&tl) else {
            return Ok(());
        };
        for track in &mut timeline.subtitles {
            track.clear(start, end);
        }
        // The clip that followed is now clip `clip`.
        if timeline.video_gaps.len() <= clip {
            timeline.video_gaps.resize(clip.saturating_add(1), 0);
        }
        if let Some(gap) = timeline.video_gaps.get_mut(clip) {
            *gap = gap.saturating_add(frames);
        }
        Ok(())
    }

    /// Moves clip `clip` along the track (Encore: a clip dragged to another place): `gap` frames of empty track are
    /// in front of it now, and `next_gap` in front of the clip after it (so that one stays where it is). The
    /// chapters and the subtitles inside the clip, which plays at `span` (start, length), move with it by `by`; the
    /// first chapter, at the very start of the timeline, stays.
    pub fn move_timeline_video(
        &mut self,
        tl: TimelineId,
        clip: usize,
        (gap, next_gap): (u32, Option<u32>),
        span: (Tick, Tick),
        by: Tick,
    ) -> Result<(), ProjectError> {
        let timeline = self
            .timelines
            .get_mut(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;
        if clip > timeline.more_video.len() {
            return Err(ProjectError::Invalid(
                "there is no such video clip".to_string(),
            ));
        }
        let mut set = |index: usize, frames: u32| {
            if timeline.video_gaps.len() <= index {
                timeline.video_gaps.resize(index.saturating_add(1), 0);
            }
            if let Some(slot) = timeline.video_gaps.get_mut(index) {
                *slot = frames;
            }
        };
        set(clip, gap);
        if let Some(next) = next_gap {
            set(clip.saturating_add(1), next);
        }
        while timeline.video_gaps.last() == Some(&0) {
            let _ = timeline.video_gaps.pop();
        }
        let end = span.0.0.saturating_add(span.1.0);
        let last = clip >= timeline.more_video.len();
        // M6.881: the timeline ends with the last clip. Moved up, it leaves the chapters of the empty stretch that was in
        // front of it behind that end: they go, as the stretch does.
        let gone = |time: Tick| last && time < span.0 && time.0 >= end.saturating_add(by.0);
        let behind: Vec<usize> = timeline
            .chapters
            .iter()
            .enumerate()
            .filter(|(at, chapter)| *at > 0 && gone(chapter.time))
            .map(|(at, _)| at)
            .collect();
        for at in behind.into_iter().rev() {
            self.remove_chapter(tl, at)?;
        }
        let Some(timeline) = self.timelines.get_mut(&tl) else {
            return Ok(());
        };
        // M6.820: the subtitles shown while it plays go with it.
        let subtitles_end = Tick(if last { i64::MAX } else { end });
        for track in &mut timeline.subtitles {
            track.move_with_clip((span.0, subtitles_end), by);
        }
        for chapter in &mut timeline.chapters {
            if chapter.time.0 > 0 && chapter.time.0 >= span.0.0 && chapter.time.0 < end {
                chapter.time = Tick(chapter.time.0.saturating_add(by.0).max(0));
            }
        }
        self.map_moments(tl, &|time| {
            if time >= span.0 && time.0 < end {
                Some(Tick(time.0.saturating_add(by.0).max(0)))
            } else {
                (!gone(time)).then_some(time)
            }
        });
        // Back in time order, with what names the chapters following them (M6.428).
        self.sort_chapters(tl);
        Ok(())
    }

    /// Sets how clip `clip` (0 = the first) of timeline `tl` is trimmed. `cut` is the part of the timeline that
    /// goes away, as (start, length): its chapters go with it (one sitting exactly on its start stays when
    /// `keep_first`: the chapter at a clip's head), and what follows moves up.
    pub fn trim_timeline_video(
        &mut self,
        tl: TimelineId,
        clip: usize,
        trim: ClipTrim,
        cut: Option<((Tick, Tick), bool)>,
    ) -> Result<(), ProjectError> {
        let timeline = self
            .timelines
            .get_mut(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;
        if clip > timeline.more_video.len() {
            return Err(ProjectError::Invalid(
                "there is no such video clip".to_string(),
            ));
        }
        if trim.end.is_some_and(|end| end <= trim.start) {
            return Err(ProjectError::Invalid(
                "a trimmed clip must keep some frames".to_string(),
            ));
        }
        if timeline.video_trims.len() <= clip {
            timeline
                .video_trims
                .resize(clip.saturating_add(1), ClipTrim::default());
        }
        if let Some(slot) = timeline.video_trims.get_mut(clip) {
            *slot = trim;
        }
        while timeline.video_trims.last() == Some(&ClipTrim::default()) {
            let _ = timeline.video_trims.pop();
        }
        match cut {
            Some((range, keep_first)) => self.cut_timeline_range(tl, range, keep_first),
            None => Ok(()),
        }
    }

    /// Makes room in timeline `tl` where clip `clip` grows by `by`, at its head (`head`) or its end, which is at
    /// `from`: the chapters at or after it (after it only at the head: the chapter there stays) and the subtitles move
    /// later. The first chapter never moves.
    pub fn grow_timeline_video(
        &mut self,
        tl: TimelineId,
        clip: usize,
        (from, by): (Tick, Tick),
        head: bool,
    ) -> Result<(), ProjectError> {
        let timeline = self
            .timelines
            .get_mut(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;
        let last = clip >= timeline.more_video.len();
        for track in &mut timeline.subtitles {
            track.grow(from, by, head, last);
        }
        for chapter in timeline.chapters.iter_mut().skip(1) {
            let moves = if head {
                chapter.time > from
            } else {
                chapter.time >= from
            };
            if moves {
                chapter.time = Tick(chapter.time.0.saturating_add(by.0));
            }
        }
        self.map_moments(tl, &|time| {
            Some(if time >= from {
                Tick(time.0.saturating_add(by.0))
            } else {
                time
            })
        });
        Ok(())
    }

    /// Puts what is at a moment of timeline `tl`'s video where `place` says its picture is after an edit (`None`: gone):
    /// the chapters' poster frames (a chapter without one shows its own frame; M6.862), the manual layer break
    /// (without one it is chosen automatically; M6.864) and the frame a pop-up menu is shown over in the editor (back
    /// to the first; M6.893).
    fn map_moments(&mut self, tl: TimelineId, place: &dyn Fn(Tick) -> Option<Tick>) {
        if let Some(timeline) = self.timelines.get_mut(&tl) {
            for chapter in &mut timeline.chapters {
                chapter.poster = chapter.poster.and_then(place);
            }
        }
        if let Some(point) = self.settings.layer_break
            && point.timeline == tl
        {
            self.settings.layer_break =
                place(point.time).map(|time| crate::LayerBreakPoint { time, ..point });
        }
        for background in self
            .menus
            .values_mut()
            .filter_map(|menu| menu.popup_background.as_mut())
            .filter(|background| background.timeline == tl)
        {
            background.time = place(background.time).unwrap_or(Tick::ZERO);
        }
    }

    /// Takes `duration` out of timeline `tl` at `start`: the chapters in it go (the first chapter never does; one
    /// exactly at `start` stays when `keep_first`), and the chapters after it move up by `duration`. So do the
    /// subtitles (M6.820).
    fn cut_timeline_range(
        &mut self,
        tl: TimelineId,
        (start, duration): (Tick, Tick),
        keep_first: bool,
    ) -> Result<(), ProjectError> {
        let timeline = self
            .timelines
            .get_mut(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;
        let end = Tick(start.0.saturating_add(duration.0));
        let gone: Vec<usize> = timeline
            .chapters
            .iter()
            .enumerate()
            .filter(|(at, chapter)| {
                let inside = chapter.time >= start && chapter.time < end;
                *at > 0 && inside && !(keep_first && chapter.time == start)
            })
            .map(|(at, _)| at)
            .collect();
        for at in gone.into_iter().rev() {
            self.remove_chapter(tl, at)?;
        }
        let Some(timeline) = self.timelines.get_mut(&tl) else {
            return Ok(());
        };
        for track in &mut timeline.subtitles {
            track.cut(start, duration);
        }
        for chapter in &mut timeline.chapters {
            if chapter.time >= end {
                chapter.time = Tick(chapter.time.0.saturating_sub(duration.0));
            }
        }
        // (A layer break at the head of the clip stays there, as the chapter does.)
        let at_head = self
            .settings
            .layer_break
            .filter(|point| keep_first && point.timeline == tl && point.time == start);
        self.map_moments(tl, &|time| {
            if time < start {
                Some(time)
            } else {
                (time >= end).then(|| Tick(time.0.saturating_sub(duration.0)))
            }
        });
        self.settings.layer_break = at_head.or(self.settings.layer_break);
        let Some(timeline) = self.timelines.get(&tl) else {
            return Ok(());
        };
        // A chapter that moved up on to one that stayed: one of the two is enough.
        let doubled: Vec<usize> = timeline
            .chapters
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| matches!(pair, [a, b] if a.time == b.time))
            .map(|(at, _)| at.saturating_add(1))
            .collect();
        for at in doubled.into_iter().rev() {
            self.merge_chapter_into_previous(tl, at)?;
        }
        Ok(())
    }

    /// Remove a chapter by index; the first chapter cannot be removed.
    pub fn remove_chapter(&mut self, tl: TimelineId, index: usize) -> Result<(), ProjectError> {
        let timeline = self
            .timelines
            .get_mut(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;

        if index == 0 {
            return Err(ProjectError::Invalid(
                "cannot remove the first chapter".to_string(),
            ));
        }
        if index >= timeline.chapters.len() {
            return Err(ProjectError::Invalid(
                "chapter index out of range".to_string(),
            ));
        }

        timeline.chapters.remove(index);
        // What named the chapter is not set any more (links) or goes (chapter playlist entries, parental
        // chapters); what named a later chapter follows it down one (M6.428).
        self.remap_chapters(tl, &|old| match old.cmp(&index) {
            std::cmp::Ordering::Less => Some(old),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(old.saturating_sub(1)),
        });
        Ok(())
    }

    /// Removes chapter `index` (not the first) of timeline `tl`, which sits at the same time as the one before it:
    /// what named it names that one (M6.428).
    fn merge_chapter_into_previous(
        &mut self,
        tl: TimelineId,
        index: usize,
    ) -> Result<(), ProjectError> {
        let timeline = self
            .timelines
            .get_mut(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;
        if index == 0 || index >= timeline.chapters.len() {
            return Err(ProjectError::Invalid(
                "chapter index out of range".to_string(),
            ));
        }
        timeline.chapters.remove(index);
        self.remap_chapters(tl, &|old| {
            Some(if old >= index {
                old.saturating_sub(1)
            } else {
                old
            })
        });
        Ok(())
    }

    /// Move a chapter to a new time; the first chapter cannot move.
    pub fn move_chapter(
        &mut self,
        tl: TimelineId,
        index: usize,
        time: Tick,
    ) -> Result<usize, ProjectError> {
        let timeline = self
            .timelines
            .get_mut(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;

        if index == 0 {
            return Err(ProjectError::Invalid(
                "cannot move the first chapter".to_string(),
            ));
        }
        if index >= timeline.chapters.len() {
            return Err(ProjectError::Invalid(
                "chapter index out of range".to_string(),
            ));
        }
        if time <= Tick::ZERO {
            return Err(ProjectError::Invalid(
                "chapter time must be positive".to_string(),
            ));
        }
        if timeline
            .chapters
            .iter()
            .enumerate()
            .any(|(i, c)| i != index && c.time == time)
        {
            return Err(ProjectError::Invalid(
                "chapter time already exists".to_string(),
            ));
        }

        let Some(old) = timeline.chapters.get(index).cloned() else {
            return Err(ProjectError::Invalid(
                "chapter index out of range".to_string(),
            ));
        };

        timeline.chapters.remove(index);
        let pos = timeline
            .chapters
            .iter()
            .position(|c| c.time > time)
            .unwrap_or(timeline.chapters.len());
        timeline.chapters.insert(
            pos,
            Chapter {
                time,
                name: old.name,
                poster: old.poster,
            },
        );
        // The chapter is now at `pos`, the ones it passed one place nearer its old one: what names them follows
        // (M6.428).
        self.remap_chapters(tl, &|old| {
            if old == index {
                return Some(pos);
            }
            let taken_out = if old > index { old - 1 } else { old };
            Some(if taken_out >= pos {
                taken_out + 1
            } else {
                taken_out
            })
        });
        Ok(pos)
    }

    /// Rename a chapter. Surrounding whitespace is dropped; an empty name falls back to the numbered label in the
    /// user interface.
    pub fn rename_chapter(
        &mut self,
        tl: TimelineId,
        index: usize,
        name: &str,
    ) -> Result<(), ProjectError> {
        let timeline = self
            .timelines
            .get_mut(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;
        let chapter = timeline
            .chapters
            .get_mut(index)
            .ok_or_else(|| ProjectError::Invalid("chapter index out of range".to_string()))?;
        chapter.name = name.trim().to_string();
        Ok(())
    }

    /// Set or clear a chapter's poster frame.
    pub fn set_poster_frame(
        &mut self,
        tl: TimelineId,
        index: usize,
        poster: Option<Tick>,
    ) -> Result<(), ProjectError> {
        let timeline = self
            .timelines
            .get_mut(&tl)
            .ok_or_else(|| ProjectError::Invalid("timeline does not exist".to_string()))?;
        let chapter = timeline
            .chapters
            .get_mut(index)
            .ok_or_else(|| ProjectError::Invalid("chapter index out of range".to_string()))?;
        if poster.is_some_and(|poster| poster < Tick::ZERO) {
            return Err(ProjectError::Invalid(
                "poster frame must not be negative".to_string(),
            ));
        }
        chapter.poster = poster;
        Ok(())
    }

    /// Borrow a timeline.
    pub fn timeline(&self, id: TimelineId) -> Option<&Timeline> {
        self.timelines.get(&id)
    }

    /// Mutably borrow a timeline.
    pub fn timeline_mut(&mut self, id: TimelineId) -> Option<&mut Timeline> {
        self.timelines.get_mut(&id)
    }
}

#[cfg(test)]
mod flowchart_tests {
    use super::{FLOWCHART_DISC, FlowPoint, Project};
    use std::path::Path;

    #[test]
    fn moved_flowchart_nodes_are_saved_only_when_there_are_any()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let text = serde_json::to_string(&project)?;
        assert!(!text.contains("flowchart"), "{text}");

        let asset = project.add_asset(Path::new("movie.m2v"))?;
        let timeline = project.add_timeline(asset, None)?;
        assert!(project.flowchart_node_exists(FLOWCHART_DISC));
        assert!(project.flowchart_node_exists(timeline.0));
        assert!(!project.flowchart_node_exists(asset.0));
        assert!(!project.flowchart_node_exists(999));

        project
            .flowchart
            .insert(timeline.0, FlowPoint { x: 40, y: 300 });
        let text = serde_json::to_string(&project)?;
        assert!(
            text.contains(&format!(
                "\"flowchart\":{{\"{}\":{{\"x\":40,\"y\":300}}}}",
                timeline.0
            )),
            "{text}"
        );
        let back: Project = serde_json::from_str(&text)?;
        assert_eq!(
            back.flowchart.get(&timeline.0),
            Some(&FlowPoint { x: 40, y: 300 })
        );
        Ok(())
    }
}

#[cfg(test)]
mod render_quality_tests {
    use super::Project;
    use std::path::Path;

    /// M6.649: "Use Maximum Render Quality" is on for a new asset and for one a project saved before (which
    /// stored it only when on); turned off, it is stored and opens off.
    #[test]
    fn maximum_render_quality_is_on_unless_turned_off() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let asset = project.add_asset(Path::new("movie.mp4"))?;
        let quality = |project: &Project| project.assets.get(&asset).map(|a| a.max_render_quality);
        assert_eq!(quality(&project), Some(true));
        let text = serde_json::to_string(&project)?;
        assert!(!text.contains("maxRenderQuality"), "{text}");
        // An older project's asset says nothing of it: on.
        let back: Project = serde_json::from_str(&text)?;
        assert_eq!(quality(&back), Some(true));
        if let Some(found) = project.assets.get_mut(&asset) {
            found.max_render_quality = false;
        }
        let text = serde_json::to_string(&project)?;
        assert!(text.contains("\"maxRenderQuality\":false"), "{text}");
        let back: Project = serde_json::from_str(&text)?;
        assert_eq!(quality(&back), Some(false));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    /// M6.701: "Same as Source Frame Rate" keeps the format's size and takes the source's exact rate: 23.976 is not
    /// 24, a 29.97 or 25 frames/s source at 1080 lines takes the interlaced format at that rate (1440-wide stays
    /// 1440-wide), and a rate no format has at that size (50 or 59.94 at 1080, 30, 0) or an SD disc has none.
    #[test]
    fn a_format_takes_the_source_rate_at_its_size() {
        use super::BdVideo;
        assert_eq!(
            BdVideo::Hd720p50.with_source_frame_rate(24_000, 1001),
            Some(BdVideo::Hd720p23)
        );
        assert_eq!(
            BdVideo::Hd720p50.with_source_frame_rate(24, 1),
            Some(BdVideo::Hd720p24)
        );
        assert_eq!(
            BdVideo::Hd720p23.with_source_frame_rate(60_000, 1001),
            Some(BdVideo::Hd720p59)
        );
        assert_eq!(
            BdVideo::Hd1080p24.with_source_frame_rate(30_000, 1001),
            Some(BdVideo::Hd1080i59)
        );
        assert_eq!(
            BdVideo::Hd1080p23.with_source_frame_rate(25, 1),
            Some(BdVideo::Hd1080i50)
        );
        assert_eq!(
            BdVideo::Hd1080i59.with_source_frame_rate(48_000, 2002),
            Some(BdVideo::Hd1080p23)
        );
        assert_eq!(
            BdVideo::Hd1440p24.with_source_frame_rate(30_000, 1001),
            Some(BdVideo::Hd1440i59)
        );
        for (num, den) in [(60_000, 1001), (50, 1), (30, 1), (0, 1), (24, 0)] {
            assert_eq!(
                BdVideo::Hd1080p24.with_source_frame_rate(num, den),
                None,
                "{num}/{den}"
            );
        }
        assert_eq!(BdVideo::Sd.with_source_frame_rate(24_000, 1001), None);
    }

    /// M13.17: chapters for levels 6 and 4 make three versions: 6 to 8 plays both chapters, 4 and 5 the first's
    /// alternative, 1 to 3 both alternatives; each version's parental ID has a bit for each of its levels. A chapter
    /// for level 8 alone makes two; none, none. An out-of-range chapter, a level 1 and a sound are problems.
    #[test]
    fn parental_chapters_make_a_version_for_each_range_of_levels() -> Result<(), crate::ProjectError>
    {
        use super::{ParentalChapter, Project};
        let mut project = Project::default();
        let video = project.add_asset(std::path::Path::new("movie.m2v"))?;
        let bars = project.add_asset(std::path::Path::new("bars.m2v"))?;
        let sound = project.add_asset(std::path::Path::new("sound.wav"))?;
        let id = project.add_timeline(video, None)?;
        let timeline = project
            .timeline_mut(id)
            .ok_or_else(|| crate::ProjectError::Invalid("no timeline".to_string()))?;
        assert!(timeline.parental_variants().is_empty());
        timeline.parental_chapters = vec![
            ParentalChapter {
                chapter: 0,
                level: 6,
                alternative: bars,
            },
            ParentalChapter {
                chapter: 1,
                level: 4,
                alternative: bars,
            },
        ];
        let versions: Vec<((u8, u8), Vec<bool>, u16)> = timeline
            .parental_variants()
            .into_iter()
            .map(|variant| {
                (
                    variant.levels,
                    variant.replaced.clone(),
                    variant.parental_id(),
                )
            })
            .collect();
        assert_eq!(
            versions,
            [
                ((6, 8), vec![false, false], 0x00E0),
                ((4, 5), vec![true, false], 0x0018),
                ((1, 3), vec![true, true], 0x0007),
            ]
        );
        timeline.parental_chapters.truncate(1);
        if let Some(first) = timeline.parental_chapters.first_mut() {
            first.level = 8;
        }
        let ranges: Vec<(u8, u8)> = timeline
            .parental_variants()
            .iter()
            .map(|variant| variant.levels)
            .collect();
        assert_eq!(ranges, [(8, 8), (1, 7)]);

        // One chapter: chapter 1 does not exist; a level 1 and a sound are wrong.
        timeline.parental_chapters = vec![
            ParentalChapter {
                chapter: 1,
                level: 5,
                alternative: bars,
            },
            ParentalChapter {
                chapter: 0,
                level: 1,
                alternative: bars,
            },
            ParentalChapter {
                chapter: 0,
                level: 5,
                alternative: sound,
            },
        ];
        let problems = project
            .check()
            .into_iter()
            .filter(|problem| problem.code == "badParentalChapter")
            .count();
        assert_eq!(problems, 3);
        Ok(())
    }

    /// The sound and video files testers bring are taken as audio and video, whatever the case of the name.
    #[test]
    fn common_media_extensions_are_recognised() {
        use std::path::Path;
        for name in [
            "a.wav", "a.ac3", "a.dts", "a.mp3", "a.AAC", "a.m4a", "a.mka", "a.mp2", "a.ogg",
            "a.oga", "a.opus", "a.flac", "a.aiff", "a.caf", "a.eac3", "a.EC3", "a.aifc", "a.w64",
            "a.au", "a.snd", "a.dtshd", "a.DTSMA",
        ] {
            assert_eq!(
                AssetKind::guess_from_path(Path::new(name)),
                AssetKind::Audio,
                "{name}"
            );
        }
        for name in [
            "v.mp4", "v.m4v", "v.mov", "v.MKV", "v.webm", "v.avi", "v.mpg", "v.vob", "v.m2ts",
            "v.mts", "v.m2t", "v.ts", "v.f4v", "v.flv",
        ] {
            assert_eq!(
                AssetKind::guess_from_path(Path::new(name)),
                AssetKind::Video,
                "{name}"
            );
        }
        // Files the decoders cannot read stay out.
        for name in ["a.wma", "v.wmv", "v.swf", "notes.docx"] {
            assert_eq!(
                AssetKind::guess_from_path(Path::new(name)),
                AssetKind::Other,
                "{name}"
            );
        }
    }

    /// An EffectCraft project shown as a chosen composition is opened by a name under the project file; any
    /// other asset by its own path.
    #[test]
    fn a_chosen_composition_is_part_of_the_media_path() {
        let mut project = Project::default();
        let Ok(id) = project.add_asset(std::path::Path::new("demo.ecproj")) else {
            return;
        };
        let path = project.assets.get(&id).map(|asset| asset.path.clone());
        let media = |project: &Project| {
            project
                .assets
                .get(&id)
                .map(|asset| asset.media_path().into_owned())
        };
        assert_eq!(media(&project), path);
        if let Some(asset) = project.assets.get_mut(&id) {
            asset.composition = Some("Lower/Third 100%".to_owned());
        }
        let separator = std::path::MAIN_SEPARATOR;
        assert_eq!(
            media(&project),
            path.as_ref()
                .map(|path| format!("{path}{separator}Lower%2FThird 100%25.ecproj"))
        );
        // A composition on a file that is not an EffectCraft project changes nothing.
        if let Some(asset) = project.assets.get_mut(&id) {
            asset.path = "clip.mp4".to_owned();
        }
        assert_eq!(media(&project).as_deref(), Some("clip.mp4"));
    }

    #[test]
    fn bdxl_capacities_are_offered_for_blu_ray() -> Result<(), Box<dyn std::error::Error>> {
        use super::{Capacity, DiscKind};
        assert_eq!(
            Capacity::choices(DiscKind::BluRay).last(),
            Some(&Capacity::Bd128)
        );
        assert!(!Capacity::choices(DiscKind::Dvd).contains(&Capacity::Bd100));
        assert_eq!(Capacity::Bd128.bytes(), 128_001_769_472);
        // Saved as "bd100" / "bd128".
        assert_eq!(serde_json::to_string(&Capacity::Bd100)?, "\"bd100\"");
        let parsed: Capacity = serde_json::from_str("\"bd128\"")?;
        assert_eq!(parsed, Capacity::Bd128);
        Ok(())
    }

    use super::{AssetKind, Project, Tick, TimelineId};
    use crate::AssetId;
    use std::error::Error;
    use std::path::Path;

    #[test]
    fn shared_ids_and_chapters() -> Result<(), Box<dyn Error>> {
        let mut p = Project::default();

        let asset = p.add_asset(Path::new("movie.mp4"))?;
        assert_eq!(asset, AssetId(1));

        let tl = p.add_timeline(asset, None)?;
        assert_eq!(tl, TimelineId(2));
        assert_eq!(p.alloc_id()?, 3);

        let idx = p.add_chapter(tl, Tick(100), None)?;
        assert_eq!(idx, 1);
        let idx = p.add_chapter(tl, Tick(50), None)?;
        assert_eq!(idx, 1);
        let idx = p.add_chapter(tl, Tick(150), None)?;
        assert_eq!(idx, 3);

        let tl_ref = p.timeline(tl).ok_or("missing timeline")?;
        let times: Vec<Tick> = tl_ref.chapters.iter().map(|c| c.time).collect();
        assert_eq!(times, vec![Tick::ZERO, Tick(50), Tick(100), Tick(150)]);

        assert!(p.add_chapter(tl, Tick(50), None).is_err());
        assert!(p.remove_chapter(tl, 0).is_err());
        assert!(p.move_chapter(tl, 0, Tick(200)).is_err());

        let new_idx = p.move_chapter(tl, 3, Tick(75))?;
        assert_eq!(new_idx, 2);

        let tl_ref = p.timeline(tl).ok_or("missing timeline")?;
        let times: Vec<Tick> = tl_ref.chapters.iter().map(|c| c.time).collect();
        assert_eq!(times, vec![Tick::ZERO, Tick(50), Tick(75), Tick(100)]);

        Ok(())
    }

    #[test]
    fn rename_chapter_trims_and_checks_the_index() -> Result<(), Box<dyn Error>> {
        let mut p = Project::default();
        let asset = p.add_asset(Path::new("movie.mp4"))?;
        let tl = p.add_timeline(asset, None)?;
        let idx = p.add_chapter(tl, Tick(100), None)?;

        p.rename_chapter(tl, idx, "  Opening  ")?;
        let name = p
            .timeline(tl)
            .and_then(|timeline| timeline.chapters.get(idx))
            .map(|chapter| chapter.name.clone());
        assert_eq!(name.as_deref(), Some("Opening"));

        assert!(p.rename_chapter(tl, 9, "x").is_err());
        assert!(p.rename_chapter(TimelineId(99), 0, "x").is_err());
        Ok(())
    }

    #[test]
    fn asset_kind_guess() {
        assert_eq!(
            AssetKind::guess_from_path(Path::new("a.MP4")),
            AssetKind::Video
        );
        assert_eq!(
            AssetKind::guess_from_path(Path::new("a.wav")),
            AssetKind::Audio
        );
        assert_eq!(
            AssetKind::guess_from_path(Path::new("a.PNG")),
            AssetKind::Image
        );
        assert_eq!(
            AssetKind::guess_from_path(Path::new("intro.ecproj")),
            AssetKind::Video
        );
        assert_eq!(
            AssetKind::guess_from_path(Path::new("score.scraft")),
            AssetKind::Audio
        );
        assert_eq!(
            AssetKind::guess_from_path(Path::new("menu.psd")),
            AssetKind::Image
        );
        assert_eq!(
            AssetKind::guess_from_path(Path::new("a.srt")),
            AssetKind::Subtitle
        );
        assert_eq!(
            AssetKind::guess_from_path(Path::new("a.unknown")),
            AssetKind::Other
        );
    }
}
