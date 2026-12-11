use crate::IfoError;

/// DVD video standard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standard {
    /// NTSC, 29.97 fps rate marker.
    Ntsc,
    /// PAL, 25 fps rate marker.
    Pal,
}

/// The picture size of a title set's video, as the video attributes name it (the "source resolution" field; the
/// first size of each pair is for 525/60 discs, the second for 625/50).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Resolution {
    /// 720x480 / 720x576.
    #[default]
    Full,
    /// 704x480 / 704x576.
    Cropped,
    /// 352x480 / 352x576.
    Half,
    /// 352x240 / 352x288.
    Quarter,
}

impl Resolution {
    /// The field's value.
    fn code(self) -> u8 {
        match self {
            Resolution::Full => 0,
            Resolution::Cropped => 1,
            Resolution::Half => 2,
            Resolution::Quarter => 3,
        }
    }

    /// The size of a picture `width` x `height` on a disc of `standard`, when it is one a DVD has.
    #[must_use]
    pub fn of_picture(width: u16, height: u16, standard: Standard) -> Option<Resolution> {
        let (full, half) = match standard {
            Standard::Ntsc => (480, 240),
            Standard::Pal => (576, 288),
        };
        match (width, height) {
            (720, h) if h == full => Some(Resolution::Full),
            (704, h) if h == full => Some(Resolution::Cropped),
            (352, h) if h == full => Some(Resolution::Half),
            (352, h) if h == half => Some(Resolution::Quarter),
            _ => None,
        }
    }
}

/// Video attributes: MPEG-2 (or MPEG-1, M6.350), 4:3 or 16:9, one of the DVD picture sizes.
///
/// Byte 1 holds the source resolution in bits 5 to 3 (0 = 720x480/576, 1 = 704x480/576, 2 = 352x480/576,
/// 3 = 352x240/288), between the line 21 flags (bits 7 and 6) and the letterboxed flag (bit 2), as the DVD-Video
/// information pages (dvd.sourceforge.net/dvdinfo/ifo.html) and the Linux DVB API documentation of
/// `video_attributes_t` both give it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoAttr {
    /// Selected video standard.
    pub standard: Standard,
    /// 16:9 (anamorphic) instead of 4:3; automatic pan/scan is then disallowed, letterbox allowed.
    pub wide: bool,
    /// The picture size.
    pub resolution: Resolution,
    /// MPEG-1 video (the coding mode bits 0 instead of MPEG-2's 1; 352x240 / 352x288, 4:3).
    pub mpeg1: bool,
}

impl VideoAttr {
    /// Encode as the two-byte DVD video attribute field.
    pub fn to_bytes(&self) -> [u8; 2] {
        let standard = match self.standard {
            Standard::Ntsc => 0x00,
            Standard::Pal => 0x10,
        };
        let coding = if self.mpeg1 { 0x00 } else { 0x40 };
        // byte 0: coding (MPEG-1 0, MPEG-2 1) << 6 | standard << 4 | aspect << 2 | pan/scan disallowed << 1 | letterbox disallowed.
        // 16:9: no pan/scan vectors, letterbox allowed. 4:3: neither display conversion applies, both disallowed
        // (as Encore and other authoring tools write it).
        let aspect = if self.wide { 0x0C | 0x02 } else { 0x03 };
        [coding | standard | aspect, self.resolution.code() << 3]
    }

    /// Decode the two-byte DVD video attribute field.
    ///
    /// M6.717: every value the attribute pages define reads (another tool's disc may set them): the aspect ratio
    /// 4:3 (0) or 16:9 (3) with either display conversion disallowed or not (bits 1 and 0), and in the second byte
    /// the line 21 closed caption flags (bits 7 and 6), the letterboxed flag (bit 2), the film mode flag (bit 0) and
    /// the bit between them. Only the reserved values are refused: aspect ratios 1 and 2, resolutions 4 to 7.
    pub fn from_bytes(b: [u8; 2]) -> Result<Self, IfoError> {
        let (standard, mpeg1) = match b[0] & 0xF0 {
            0x40 => (Standard::Ntsc, false),
            0x50 => (Standard::Pal, false),
            0x00 => (Standard::Ntsc, true),
            0x10 => (Standard::Pal, true),
            _ => return Err(IfoError("unsupported video attributes".to_string())),
        };
        let wide = match (b[0] >> 2) & 0x03 {
            0 => false,
            3 => true,
            _ => return Err(IfoError("unsupported video aspect flags".to_string())),
        };
        let resolution = match (b[1] >> 3) & 0x07 {
            0 => Resolution::Full,
            1 => Resolution::Cropped,
            2 => Resolution::Half,
            3 => Resolution::Quarter,
            _ => return Err(IfoError("unsupported video resolution".to_string())),
        };
        Ok(Self {
            standard,
            wide,
            resolution,
            mpeg1,
        })
    }
}

/// Audio coding type supported by M2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCoding {
    /// AC-3.
    Ac3,
    /// MPEG-1 audio (Layer II).
    Mpeg1,
    /// LPCM.
    Lpcm,
    /// DTS.
    Dts,
}

/// M2 audio attributes: 48 kHz, 16-bit/LPCM or AC-3, optional ISO 639-1 language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioAttr {
    /// Audio coding type.
    pub coding: AudioCoding,
    /// Channel count, normally 1..=8.
    pub channels: u8,
    /// Optional two-byte ISO 639-1 language code.
    pub language: Option<[u8; 2]>,
    /// LPCM word length in bits (16 or 24); 16 for the other codings.
    pub bits: u8,
    /// Sampling frequency in Hz (48000, or 96000 for LPCM).
    pub sample_rate: u32,
}

impl AudioAttr {
    /// Encode as the eight-byte DVD audio attribute field.
    pub fn to_bytes(&self) -> [u8; 8] {
        let coding = match self.coding {
            AudioCoding::Ac3 => 0,
            AudioCoding::Mpeg1 => 2,
            AudioCoding::Lpcm => 4,
            AudioCoding::Dts => 6,
        };
        let lang_type = if self.language.is_some() { 1 } else { 0 };
        let ch = self.channels.saturating_sub(1).min(7);
        let mut out = [0u8; 8];
        out[0] = (coding << 5) | (lang_type << 2);
        // Quantization (0: 16 bits, 2: 24) and sampling frequency (0: 48 kHz, 1: 96 kHz) above the channels.
        let quant: u8 = if self.bits == 24 { 2 } else { 0 };
        let rate: u8 = u8::from(self.sample_rate == 96_000);
        out[1] = (quant << 6) | (rate << 4) | ch;
        if let Some(lang) = self.language {
            out[2] = lang[0];
            out[3] = lang[1];
        }
        out
    }

    /// Decode the eight-byte DVD audio attribute field.
    ///
    /// M6.717: every value the attribute pages define reads (another tool's disc may set them), though only the
    /// coding, the channels, the language, the word length and the sampling frequency are kept: the multichannel
    /// extension flag (byte 0 bit 4), the application mode (bits 1 and 0: karaoke, surround), the quantization / DRC
    /// field of a coding other than LPCM (byte 1 bits 7 and 6, DRC for MPEG audio, not defined for AC-3 and DTS),
    /// the code extension (byte 5), the application information (byte 7) and language bytes without a language
    /// type. LPCM's word length is 16, 20 or 24 bits; its quantization 3, the reserved application mode 3 and
    /// language types 2 and 3 are refused, as is a sampling frequency other than 48 kHz (or 96 kHz for LPCM).
    pub fn from_bytes(b: [u8; 8]) -> Result<Self, IfoError> {
        if b[0] & 0x03 == 0x03 {
            return Err(IfoError("invalid audio application mode".to_string()));
        }
        let coding = match b[0] >> 5 {
            0 => AudioCoding::Ac3,
            2 => AudioCoding::Mpeg1,
            4 => AudioCoding::Lpcm,
            6 => AudioCoding::Dts,
            _ => return Err(IfoError("unsupported audio coding".to_string())),
        };
        let lang_type = (b[0] >> 2) & 0x03;
        if lang_type > 1 {
            return Err(IfoError("invalid language type".to_string()));
        }
        let quant = b[1] >> 6;
        let rate = (b[1] >> 4) & 0x03;
        let bits = match (coding, quant) {
            (AudioCoding::Lpcm, 0) => 16,
            (AudioCoding::Lpcm, 1) => 20,
            (AudioCoding::Lpcm, 2) => 24,
            (AudioCoding::Lpcm, _) => {
                return Err(IfoError("unsupported audio quantization".to_string()));
            }
            _ => 16,
        };
        let sample_rate = match rate {
            0 => 48_000,
            1 if coding == AudioCoding::Lpcm => 96_000,
            _ => return Err(IfoError("unsupported audio sampling rate".to_string())),
        };
        let channels = (b[1] & 0x07) + 1;
        let language = (lang_type == 1).then_some([b[2], b[3]]);
        Ok(Self {
            coding,
            channels,
            language,
            bits,
            sample_rate,
        })
    }
}

/// Four-byte BCD time code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BcdTime(pub [u8; 4]);

fn bcd_byte(v: u8) -> u8 {
    (v / 10) << 4 | (v % 10)
}

fn bcd_decode(byte: u8) -> Result<u8, IfoError> {
    let hi = byte >> 4;
    let lo = byte & 0x0f;
    if hi > 9 || lo > 9 {
        return Err(IfoError("invalid BCD digit".to_string()));
    }
    Ok(hi * 10 + lo)
}

fn cap_u8(v: u64, max: u8) -> u8 {
    u8::try_from(v).unwrap_or(max)
}

impl BcdTime {
    /// Convert 90 kHz ticks to a non-drop BCD time code.
    pub fn from_90k(t: u64, standard: Standard) -> Self {
        let total_seconds = t / 90_000;
        let hours = cap_u8(total_seconds / 3_600, 99);
        let minutes = cap_u8((total_seconds / 60) % 60, 59);
        let seconds = cap_u8(total_seconds % 60, 59);

        let frame_ticks = match standard {
            Standard::Ntsc => 3_003,
            Standard::Pal => 3_600,
        };
        let max_frames = match standard {
            Standard::Ntsc => 29,
            Standard::Pal => 24,
        };
        let rate = match standard {
            Standard::Ntsc => 0b11,
            Standard::Pal => 0b01,
        };
        let frames = cap_u8((t % 90_000) / frame_ticks, max_frames);
        let frames_byte = (rate << 6) | bcd_byte(frames);
        Self([
            bcd_byte(hours),
            bcd_byte(minutes),
            bcd_byte(seconds),
            frames_byte,
        ])
    }

    /// Convert a BCD time code back to 90 kHz ticks.
    pub fn to_90k(&self) -> Result<u64, IfoError> {
        let hours = bcd_decode(self.0[0])?;
        let minutes = bcd_decode(self.0[1])?;
        let seconds = bcd_decode(self.0[2])?;

        let frame_byte = self.0[3];
        let rate = frame_byte >> 6;
        let frame_bcd = frame_byte & 0x3f;
        let hi = frame_bcd >> 4;
        let lo = frame_bcd & 0x0f;
        if hi > 9 || lo > 9 {
            return Err(IfoError("invalid frame BCD".to_string()));
        }
        let frames = hi * 10 + lo;

        let (frame_ticks, max_frames) = match rate {
            0b11 => (3_003u64, 29u8),
            0b01 => (3_600u64, 24u8),
            _ => return Err(IfoError("unsupported BCD frame rate".to_string())),
        };
        if frames > max_frames {
            return Err(IfoError("frame count out of range".to_string()));
        }

        // All factors are bounded by BCD digits, so these cannot overflow u64.
        let total_seconds = u64::from(hours) * 3_600 + u64::from(minutes) * 60 + u64::from(seconds);
        total_seconds
            .checked_mul(90_000)
            .and_then(|v| v.checked_add(u64::from(frames).checked_mul(frame_ticks)?))
            .ok_or_else(|| IfoError("BCD time overflow".to_string()))
    }
}

/// Eight-byte DVD VM command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VmCommand(pub [u8; 8]);

impl VmCommand {
    /// Build `JumpTT n`.
    pub fn jump_tt(title: u8) -> Self {
        Self([0x30, 0x02, 0x00, 0x00, 0x00, title, 0x00, 0x00])
    }

    /// Build `Exit`.
    pub fn exit() -> Self {
        Self([0x30, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00])
    }
}
