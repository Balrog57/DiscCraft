use crate::params::{req_str, req_u64, req_value};
use crate::{CommandResult, CommandSpec, Session};
use disccraft_project::{Capacity, DiscKind, VideoStandard};
use serde_json::Value;

use super::{always_enabled, empty_object};

/// The longest disc name, in characters.
const MAX_NAME_CHARS: usize = 128;
/// The longest disc description, in characters.
const MAX_DESCRIPTION_CHARS: usize = 4096;

pub(crate) const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "disc.setName",
        label: "Set Disc Name",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"name": string}"#,
        enabled: always_enabled,
        run: run_set_name,
        journal: true,
    },
    CommandSpec {
        id: "disc.setRomContent",
        label: "Set ROM Content Folder",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"path": string | null}"#,
        enabled: always_enabled,
        run: run_set_rom_content,
        journal: true,
    },
    CommandSpec {
        id: "disc.setLabel",
        label: "Set Disc Label",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"path": string | null}"#,
        enabled: always_enabled,
        run: run_set_label,
        journal: true,
    },
    CommandSpec {
        id: "disc.setDescription",
        label: "Set Disc Description",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"description": string}"#,
        enabled: always_enabled,
        run: run_set_description,
        journal: true,
    },
    CommandSpec {
        id: "disc.setUserOps",
        label: "Set Disc User Operations",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"prohibited": ["fastForward", ...]}"#,
        enabled: always_enabled,
        run: run_set_user_ops,
        journal: true,
    },
    CommandSpec {
        id: "disc.setAudio",
        label: "Set Disc Audio",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"track": 1..8 | null}"#,
        enabled: always_enabled,
        run: run_set_audio,
        journal: true,
    },
    CommandSpec {
        id: "disc.setAudioLanguage",
        label: "Set Disc Audio Language",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"language": "ja" | null}"#,
        enabled: always_enabled,
        run: run_set_audio_language,
        journal: true,
    },
    CommandSpec {
        id: "disc.setLayerBreak",
        label: "Set Layer Break",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"timeline": id, "time": ticks | "timecode": "00;45;12;15"} | {"timeline": null} (automatic)"#,
        enabled: always_enabled,
        run: run_set_layer_break,
        journal: true,
    },
    CommandSpec {
        id: "disc.setSubtitle",
        label: "Set Disc Subtitle",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"track": 1..32 | "off" | null}"#,
        enabled: always_enabled,
        run: run_set_subtitle,
        journal: true,
    },
    CommandSpec {
        id: "disc.setKind",
        label: "Set Disc Kind",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"kind": "dvd"|"bluRay"}"#,
        enabled: always_enabled,
        run: run_set_kind,
        journal: true,
    },
    CommandSpec {
        id: "disc.setStandard",
        label: "Set TV Standard",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"standard": "ntsc"|"pal"}"#,
        enabled: always_enabled,
        run: run_set_standard,
        journal: true,
    },
    CommandSpec {
        id: "disc.setAspect",
        label: "Set Aspect Ratio",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"aspect": "4:3"|"16:9"}"#,
        enabled: always_enabled,
        run: run_set_aspect,
        journal: true,
    },
    CommandSpec {
        id: "disc.setBlurayVideo",
        label: "Set Blu-ray Video",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"video": "sd"|"1080p23.976"|"1080p24"|"1080i59.94"|"1080i50"|"1440p23.976"|"1440p24"|"1440i59.94"|"1440i50"|"720p59.94"|"720p50"|"720p23.976"|"720p24"}"#,
        enabled: always_enabled,
        run: run_set_bluray_video,
        journal: true,
    },
    CommandSpec {
        id: "disc.matchSourceFrameRate",
        label: "Same as Source Frame Rate",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"asset": id (a video asset)}"#,
        enabled: always_enabled,
        run: run_match_source_frame_rate,
        journal: true,
    },
    CommandSpec {
        id: "disc.setBlurayCodec",
        label: "Set Blu-ray Codec",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"codec": "auto"|"h264"|"mpeg2"}"#,
        enabled: always_enabled,
        run: run_set_bluray_codec,
        journal: true,
    },
    CommandSpec {
        id: "disc.setBlurayRejectAudioTail",
        label: "Reject Blu-ray Audio Truncation",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"on": bool}"#,
        enabled: always_enabled,
        run: run_set_bluray_reject_audio_tail,
        journal: true,
    },
    CommandSpec {
        id: "disc.setBlurayRequireFlacLpcm",
        label: "Require LPCM for FLAC",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"on": bool}"#,
        enabled: always_enabled,
        run: run_set_bluray_require_flac_lpcm,
        journal: true,
    },
    CommandSpec {
        id: "disc.setBluraySourceVideoOnly",
        label: "Keep Blu-ray Source Video Unless Transcode Is Selected",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"on": bool}"#,
        enabled: always_enabled,
        run: run_set_bluray_source_video_only,
        journal: true,
    },
    CommandSpec {
        id: "disc.setCapacity",
        label: "Set Capacity",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"capacity": "dvd5"|"dvd9"|"bd25"|"bd50"|"bd100"|"bd128"|{"custom":{"bytes":n}}}"#,
        enabled: always_enabled,
        run: run_set_capacity,
        journal: true,
    },
    CommandSpec {
        id: "disc.setParentalLevel",
        label: "Set Parental Level",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"level": 0..8}"#,
        enabled: always_enabled,
        run: run_set_parental_level,
        journal: true,
    },
    CommandSpec {
        id: "disc.setRegions",
        label: "Set Regions",
        menu: &["Disc"],
        shortcut: None,
        params: r#"{"regions": [1..8]}"#,
        enabled: always_enabled,
        run: run_set_regions,
        journal: true,
    },
];

fn run_set_name(session: &mut Session, params: &Value) -> CommandResult {
    let name = req_str(params, "name")?.trim().to_owned();
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!(
            "the disc name is longer than {MAX_NAME_CHARS} characters"
        ));
    }
    session.project.settings.name = name;
    Ok(empty_object())
}

/// The folder whose files go on the disc beside the video (Encore's Build panel: DVD-ROM content / BD-ROM
/// content); `null` or an empty path for none. The folder must exist; its files are read when the disc is built.
fn run_set_rom_content(session: &mut Session, params: &Value) -> CommandResult {
    let path = match params.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(path)) if path.trim().is_empty() => None,
        Some(Value::String(path)) => Some(path.trim().to_owned()),
        Some(_) => return Err("parameter \"path\" must be a folder path or null".to_string()),
    };
    if let Some(path) = &path
        && !std::path::Path::new(path).is_dir()
    {
        return Err(format!("the folder {path} does not exist"));
    }
    session.project.settings.rom_content = path;
    Ok(empty_object())
}

/// The longest disc label path, in bytes.
const MAX_LABEL_PATH: usize = 4096;

/// The disc's label (M6.509, DiscCraft's own): the file File ▸ Create Disc Label… made (a DesignCraft document or a
/// PSD), or another one linked to the project; `null` or an empty path for none. The file must exist; the project
/// keeps it (and its path relative to the project file) when it is saved.
fn run_set_label(session: &mut Session, params: &Value) -> CommandResult {
    let path = match params.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(path)) if path.trim().is_empty() => None,
        Some(Value::String(path)) => Some(path.trim().to_owned()),
        Some(_) => return Err("parameter \"path\" must be a file path or null".to_string()),
    };
    if let Some(path) = &path {
        if path.len() > MAX_LABEL_PATH {
            return Err(format!(
                "the label's path is longer than {MAX_LABEL_PATH} bytes"
            ));
        }
        if !std::path::Path::new(path).is_file() {
            return Err(format!("the file {path} does not exist"));
        }
    }
    // The path as given, made absolute (a relative one would follow the current folder, not the project).
    let path = path.map(|path| {
        std::path::absolute(&path).map_or(path, |absolute| absolute.to_string_lossy().into_owned())
    });
    session.project.settings.disc_label = path;
    Ok(empty_object())
}

fn run_set_description(session: &mut Session, params: &Value) -> CommandResult {
    let description = req_str(params, "description")?;
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(format!(
            "the disc description is longer than {MAX_DESCRIPTION_CHARS} characters"
        ));
    }
    session.project.settings.description = description;
    Ok(empty_object())
}

/// The audio track a disc selects when it starts (`null`: the player's choice).
fn run_set_audio(session: &mut Session, params: &Value) -> CommandResult {
    let track = match params.get("track") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| (1..=8).contains(n))
                .ok_or_else(|| "parameter \"track\" must be 1 to 8 or null".to_string())?,
        ),
    };
    session.project.settings.audio_default = track;
    Ok(empty_object())
}

/// The language (ISO 639-1, two letters) of audio without its own; `null` (or empty) follows DiscCraft's display
/// language when the disc is built.
fn run_set_audio_language(session: &mut Session, params: &Value) -> CommandResult {
    let language = match params.get("language") {
        None | Some(Value::Null) => None,
        Some(Value::String(code)) if code.trim().is_empty() => None,
        Some(Value::String(code)) => {
            let code = code.trim().to_ascii_lowercase();
            if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_lowercase()) {
                return Err(
                    "parameter \"language\" must be a two-letter ISO 639-1 code or null"
                        .to_string(),
                );
            }
            Some(code)
        }
        Some(_) => {
            return Err(
                "parameter \"language\" must be a two-letter ISO 639-1 code or null".to_string(),
            );
        }
    };
    session.project.settings.audio_language = language;
    Ok(empty_object())
}

/// The manual layer break of a dual-layer DVD: a timeline and a time in it (ticks, or a timecode in the disc's
/// format); `"timeline": null` goes back to the automatic one. The time must be within the timeline's chapters'
/// range start (0) and is taken at the frame nearest to it when the disc is built.
fn run_set_layer_break(session: &mut Session, params: &Value) -> CommandResult {
    let timeline = match params.get("timeline") {
        None | Some(Value::Null) => {
            session.project.settings.layer_break = None;
            return Ok(empty_object());
        }
        Some(value) => value
            .as_u64()
            .map(disccraft_project::TimelineId)
            .ok_or_else(|| "parameter \"timeline\" must be a timeline id or null".to_string())?,
    };
    match session.project.timeline(timeline) {
        None => return Err(format!("timeline {} does not exist", timeline.0)),
        Some(found) if found.is_empty() => {
            return Err(format!("timeline {} has no video", timeline.0));
        }
        Some(_) => {}
    }
    let time = match (params.get("time"), params.get("timecode")) {
        (Some(value), _) => value
            .as_i64()
            .filter(|ticks| *ticks >= 0)
            .map(disccraft_project::Tick)
            .ok_or_else(|| "parameter \"time\" must be a tick count from 0".to_string())?,
        (None, Some(Value::String(text))) => {
            disccraft_project::parse_time(text.trim(), &session.project.settings)
                .map_err(|error| format!("parameter \"timecode\": {error}"))?
        }
        _ => return Err("give \"time\" (ticks) or \"timecode\"".to_string()),
    };
    // On a frame of the timeline (M6.864): past its end, the build stopped.
    let time = super::timeline::time_on_timeline(session, timeline, time)?;
    session.project.settings.layer_break =
        Some(disccraft_project::LayerBreakPoint { timeline, time });
    Ok(empty_object())
}

/// The subtitle a disc selects when it starts (`null`: the player's choice; `"off"`: none).
fn run_set_subtitle(session: &mut Session, params: &Value) -> CommandResult {
    use disccraft_project::SubtitleDefault;
    let choice = match params.get("track") {
        None | Some(Value::Null) => SubtitleDefault::NoChange,
        Some(Value::String(text)) if text == "off" => SubtitleDefault::Off,
        Some(value) => SubtitleDefault::Stream(
            value
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| (1..=32).contains(n))
                .ok_or_else(|| {
                    "parameter \"track\" must be 1 to 32, \"off\" or null".to_string()
                })?,
        ),
    };
    session.project.settings.subtitle_default = choice;
    Ok(empty_object())
}

fn run_set_user_ops(session: &mut Session, params: &Value) -> CommandResult {
    session.project.settings.prohibited_ops = super::user_ops_param(params)?;
    Ok(empty_object())
}

fn run_set_kind(session: &mut Session, params: &Value) -> CommandResult {
    let value = req_value(params, "kind")?;
    let kind: DiscKind = serde_json::from_value(value.clone())
        .map_err(|error| format!("parameter \"kind\" must be \"dvd\" or \"bluRay\": {error}"))?;

    let before = session.project.settings.clone();
    if session.project.settings.kind != kind {
        session.project.settings.kind = kind;
        session.project.settings.capacity = match kind {
            DiscKind::Dvd => Capacity::Dvd5,
            DiscKind::BluRay => Capacity::Bd25,
        };
    } else {
        session.project.settings.kind = kind;
    }
    // Blu-ray with HD titles has HD menus.
    session.project.retarget_menus(&before);

    Ok(empty_object())
}

fn run_set_standard(session: &mut Session, params: &Value) -> CommandResult {
    let value = req_value(params, "standard")?;
    let standard: VideoStandard = serde_json::from_value(value.clone())
        .map_err(|error| format!("parameter \"standard\" must be \"ntsc\" or \"pal\": {error}"))?;

    let before = session.project.settings.clone();
    session.project.set_standard(standard);
    session.project.retarget_menus(&before);
    Ok(empty_object())
}

/// The disc's aspect ratio, which every title takes: the timelines follow it again (one can still be given its own
/// afterwards with `timeline.setAspect`), and slideshows always do. Menus keep theirs.
fn run_set_aspect(session: &mut Session, params: &Value) -> CommandResult {
    let aspect = req_value(params, "aspect")?.as_str().unwrap_or_default();
    session.project.settings.widescreen = match aspect {
        "4:3" => false,
        "16:9" => true,
        _ => return Err("parameter \"aspect\" must be \"4:3\" or \"16:9\"".to_string()),
    };
    for timeline in session.project.timelines.values_mut() {
        timeline.widescreen = None;
    }
    Ok(empty_object())
}

/// The video of a Blu-ray disc's titles: SD MPEG-2, or an HD H.264 format.
fn run_set_bluray_video(session: &mut Session, params: &Value) -> CommandResult {
    let id = crate::params::req_str(params, "video")?;
    let video = disccraft_project::BdVideo::from_id(&id).ok_or_else(|| {
        format!(
            "parameter \"video\" must be one of {}",
            disccraft_project::BdVideo::ALL
                .iter()
                .map(|video| video.id())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    set_bluray_video(session, video);
    Ok(empty_object())
}

fn run_match_source_frame_rate(session: &mut Session, params: &Value) -> CommandResult {
    use disccraft_project::{AssetId, AssetKind};

    let settings = &session.project.settings;
    if settings.kind != DiscKind::BluRay || settings.bd_video.is_sd() {
        return Err("Select an HD Blu-ray video profile first".to_string());
    }
    let id = AssetId(req_u64(params, "asset")?);
    let asset = session
        .project
        .assets
        .get(&id)
        .filter(|asset| asset.kind == AssetKind::Video && !asset.offline)
        .ok_or_else(|| "Select an online video asset to match".to_string())?;
    let (num, den) = disccraft_transcode::source_frame_rate(&asset.media_file())
        .map_err(|error| error.to_string())?;
    let video = settings
        .bd_video
        .with_source_frame_rate(num, den)
        .ok_or_else(|| {
            format!(
                "No Blu-ray profile at the current resolution matches {num}/{den} fps. Choose a fixed profile in the Disc panel."
            )
        })?;
    set_bluray_video(session, video);
    Ok(serde_json::json!({"video": video.id(), "fpsNumerator": num, "fpsDenominator": den}))
}

fn set_bluray_video(session: &mut Session, video: disccraft_project::BdVideo) {
    let before = session.project.settings.clone();
    session.project.settings.bd_video = video;
    // The menus move onto the HD frame (or back).
    session.project.retarget_menus(&before);
}

/// Encore's Project Settings ▸ Codec of a Blu-ray disc (M12.28).
fn run_set_bluray_codec(session: &mut Session, params: &Value) -> CommandResult {
    let id = crate::params::req_str(params, "codec")?;
    let codec = disccraft_project::BdCodec::from_id(&id)
        .ok_or_else(|| "parameter \"codec\" must be auto, h264 or mpeg2".to_string())?;
    session.project.settings.bd_codec = codec;
    Ok(empty_object())
}

fn run_set_bluray_reject_audio_tail(session: &mut Session, params: &Value) -> CommandResult {
    let on = req_value(params, "on")?
        .as_bool()
        .ok_or_else(|| "parameter \"on\" must be a boolean".to_string())?;
    if on
        && (session.project.settings.kind != DiscKind::BluRay
            || session.project.settings.bd_video.hd().is_none())
    {
        return Err("Select an HD Blu-ray video profile first".to_string());
    }
    session.project.settings.bd_reject_audio_tail = on;
    Ok(empty_object())
}

fn run_set_bluray_require_flac_lpcm(session: &mut Session, params: &Value) -> CommandResult {
    let on = req_value(params, "on")?
        .as_bool()
        .ok_or_else(|| "parameter \"on\" must be a boolean".to_string())?;
    if on && session.project.settings.kind != DiscKind::BluRay {
        return Err("Select a Blu-ray project first".to_string());
    }
    session.project.settings.bd_require_flac_lpcm = on;
    Ok(empty_object())
}

fn run_set_bluray_source_video_only(session: &mut Session, params: &Value) -> CommandResult {
    let on = req_value(params, "on")?
        .as_bool()
        .ok_or_else(|| "parameter \"on\" must be a boolean".to_string())?;
    if on
        && (session.project.settings.kind != DiscKind::BluRay
            || session.project.settings.bd_video.hd().is_none())
    {
        return Err("Select an HD Blu-ray video profile first".to_string());
    }
    session.project.settings.bd_source_video_only = on;
    Ok(empty_object())
}

fn run_set_capacity(session: &mut Session, params: &Value) -> CommandResult {
    let value = req_value(params, "capacity")?;
    let capacity: Capacity = serde_json::from_value(value.clone())
        .map_err(|error| format!("parameter \"capacity\" must be a valid capacity: {error}"))?;
    // Encore's Size ▸ Custom: within what the disc kind holds (a larger DVD is DVD9).
    if let Capacity::Custom { bytes } = capacity {
        let range = Capacity::custom_range(session.project.settings.kind);
        if !range.contains(&bytes) {
            return Err(format!(
                "a custom capacity must be between {} and {} bytes on this disc",
                range.start(),
                range.end()
            ));
        }
    }

    session.project.settings.capacity = capacity;
    Ok(empty_object())
}

fn run_set_parental_level(session: &mut Session, params: &Value) -> CommandResult {
    let level = req_value(params, "level")?
        .as_u64()
        .and_then(|level| u8::try_from(level).ok())
        .filter(|level| *level <= 8)
        .ok_or_else(|| "parameter \"level\" must be between 0 (none) and 8".to_string())?;
    session.project.settings.parental_level = level;
    Ok(empty_object())
}

fn run_set_regions(session: &mut Session, params: &Value) -> CommandResult {
    let value = req_value(params, "regions")?;
    let items = value
        .as_array()
        .ok_or_else(|| "parameter \"regions\" must be an array".to_string())?;

    let mut regions = Vec::new();
    for item in items {
        let number = item
            .as_u64()
            .ok_or_else(|| "parameter \"regions\" must contain integers".to_string())?;
        let region =
            u8::try_from(number).map_err(|_| "DVD region must be between 1 and 8".to_string())?;

        if !(1..=8).contains(&region) {
            return Err("DVD region must be between 1 and 8".to_string());
        }

        regions.push(region);
    }

    regions.sort_unstable();
    regions.dedup();
    session.project.settings.regions = regions;

    Ok(empty_object())
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::json;
    use std::error::Error;

    /// M6.905: the timelines keep their times under the other standard (until then the chapters stood between two of its
    /// frames, and a cut 150 frames in was a second later), and undo brings back the frames.
    #[test]
    fn the_standard_changed_keeps_the_timelines_times() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        let asset = session
            .project
            .add_asset(std::path::Path::new("movie.mkv"))?;
        let timeline = session.project.add_timeline(asset, None)?;
        let found = session.project.timeline_mut(timeline).ok_or("timeline")?;
        found.video_trims = vec![disccraft_project::ClipTrim {
            start: 150,
            end: Some(450),
        }];
        session.execute(
            "timeline.addChapter",
            &json!({"timeline": timeline.0, "timecode": "00;00;05;00"}),
        )?;
        let before = session.project.clone();
        session.execute("disc.setStandard", &json!({"standard": "pal"}))?;
        let found = session.project.timeline(timeline).ok_or("timeline")?;
        let trim = found.video_trim(0);
        assert_eq!((trim.start, trim.end), (125, Some(375)));
        // Five seconds of 25 frames.
        assert_eq!(found.chapters[1].time.0, 5 * 254_016_000_000);
        session.execute("edit.undo", &json!({}))?;
        assert_eq!(session.project, before);
        Ok(())
    }

    /// M14.2: the manual layer break takes a timeline and a time (ticks or a timecode), checks them, goes back to
    /// automatic with `null`, and undoes.
    #[test]
    fn the_layer_break_is_set_checked_and_undone() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        let asset = session
            .project
            .add_asset(std::path::Path::new("movie.m2v"))?;
        let timeline = session.project.add_timeline(asset, None)?;
        session.execute(
            "disc.setLayerBreak",
            &json!({"timeline": timeline.0, "timecode": "00;00;01;07"}),
        )?;
        let point = session
            .project
            .settings
            .layer_break
            .ok_or("no layer break")?;
        assert_eq!(point.timeline, timeline);
        // 1 s and 7 frames of NTSC drop-frame timecode: 37 frames of 1001/30000 s.
        assert_eq!(point.time.0, 37 * 8_475_667_200);
        session.execute(
            "disc.setLayerBreak",
            &json!({"timeline": timeline.0, "time": 5 * 8_475_667_200_i64 + 5}),
        )?;
        let fifth = Some(5 * 8_475_667_200);
        assert_eq!(
            session.project.settings.layer_break.map(|p| p.time.0),
            fifth
        );
        for bad in [
            json!({"timeline": 999, "time": 0}),
            json!({"timeline": timeline.0, "time": -1}),
            json!({"timeline": timeline.0}),
            json!({"timeline": timeline.0, "timecode": "nonsense"}),
        ] {
            assert!(
                session.execute("disc.setLayerBreak", &bad).is_err(),
                "{bad}"
            );
        }
        session.execute("disc.setLayerBreak", &json!({"timeline": null}))?;
        assert_eq!(session.project.settings.layer_break, None);
        session.execute("edit.undo", &json!({}))?;
        assert_eq!(
            session.project.settings.layer_break.map(|p| p.time.0),
            fifth
        );
        Ok(())
    }

    #[test]
    fn the_audio_language_is_set_checked_and_undone() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        // Unset: the display language decides at build time (and nothing goes into the project file).
        assert_eq!(session.project.settings.audio_language, None);
        let text = serde_json::to_string(&session.project.settings)?;
        assert!(!text.contains("audioLanguage"), "{text}");

        session.execute("disc.setAudioLanguage", &json!({"language": " EN "}))?;
        assert_eq!(
            session.project.settings.audio_language.as_deref(),
            Some("en")
        );
        let text = serde_json::to_string(&session.project.settings)?;
        assert!(text.contains("\"audioLanguage\":\"en\""), "{text}");
        for bad in [
            json!({"language": "eng"}),
            json!({"language": "j1"}),
            json!({"language": 7}),
        ] {
            assert!(session.execute("disc.setAudioLanguage", &bad).is_err());
        }
        session.execute("disc.setAudioLanguage", &json!({"language": null}))?;
        assert_eq!(session.project.settings.audio_language, None);
        session.execute("edit.undo", &json!({}))?;
        assert_eq!(
            session.project.settings.audio_language.as_deref(),
            Some("en")
        );
        Ok(())
    }

    #[test]
    fn the_blu_ray_video_is_set_and_undone() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        assert_eq!(
            session.project.settings.bd_video,
            disccraft_project::BdVideo::Sd
        );
        session.execute("disc.setBlurayVideo", &json!({"video": "1080p23.976"}))?;
        assert_eq!(
            session.project.settings.bd_video,
            disccraft_project::BdVideo::Hd1080p23
        );
        assert_eq!(
            session.project.settings.bd_video.hd(),
            Some((1920, 1080, 24_000, 1001))
        );
        // Kept in the project file.
        let text = serde_json::to_string(&session.project.settings)?;
        assert!(text.contains("\"bdVideo\":\"1080p23.976\""), "{text}");
        assert!(
            session
                .execute("disc.setBlurayVideo", &json!({"video": "1080i"}))
                .is_err()
        );
        session.execute("edit.undo", &json!({}))?;
        assert_eq!(
            session.project.settings.bd_video,
            disccraft_project::BdVideo::Sd
        );
        Ok(())
    }

    #[test]
    fn same_as_source_resolves_a_fixed_profile_and_can_be_undone() -> Result<(), Box<dyn Error>> {
        let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
            eprintln!("skipped: ffmpeg is not available");
            return Ok(());
        };
        let temp = disccraft_test_support::TempDir::new("match-source-rate")?;
        let mut session = Session::new();
        session.execute("disc.setKind", &json!({"kind": "bluRay"}))?;
        session.execute("disc.setBlurayVideo", &json!({"video": "720p50"}))?;
        for (name, rate, expected) in [
            ("fractional", "24000/1001", Some("720p23.976")),
            ("integer", "24", Some("720p24")),
            ("unsupported", "30", None),
        ] {
            let path = temp.join(format!("{name}.m2v"));
            let source = format!("color=size=1280x720:rate={rate}");
            assert!(
                std::process::Command::new(&ffmpeg)
                    .args([
                        "-v",
                        "error",
                        "-f",
                        "lavfi",
                        "-i",
                        &source,
                        "-t",
                        "0.5",
                        "-c:v",
                        "mpeg2video",
                        "-f",
                        "mpeg2video"
                    ])
                    .arg(&path)
                    .status()?
                    .success()
            );
            let asset = session.execute("asset.import", &json!({"path": path}))?["asset"].clone();
            let result = session.execute("disc.matchSourceFrameRate", &json!({"asset": asset}));
            if let Some(expected) = expected {
                assert_eq!(result?["video"], expected);
                assert_eq!(session.project.settings.bd_video.id(), expected);
                session.execute("edit.undo", &json!({}))?;
            } else {
                assert!(result.is_err_and(|error| error.contains("No Blu-ray profile")));
            }
            assert_eq!(session.project.settings.bd_video.id(), "720p50");
        }
        Ok(())
    }

    /// M10.14: the interlaced HD formats by their names; their rate is their frames'. M10.40: the 1440 x 1080 ones
    /// too, in the 1920 x 1080 frame and coded 1440 wide.
    #[test]
    fn the_blu_ray_video_can_be_1080i() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        session.execute("disc.setBlurayVideo", &json!({"video": "1080i59.94"}))?;
        let video = session.project.settings.bd_video;
        assert_eq!(video, disccraft_project::BdVideo::Hd1080i59);
        assert!(video.interlaced());
        assert_eq!(video.hd(), Some((1920, 1080, 30_000, 1001)));
        let text = serde_json::to_string(&session.project.settings)?;
        assert!(text.contains("\"bdVideo\":\"1080i59.94\""), "{text}");
        session.execute("disc.setBlurayVideo", &json!({"video": "1080i50"}))?;
        let video = session.project.settings.bd_video;
        assert_eq!(video.hd(), Some((1920, 1080, 25, 1)));
        // Every format's name in commands is its name in the project file.
        for video in disccraft_project::BdVideo::ALL {
            assert_eq!(
                serde_json::to_value(video)?,
                serde_json::Value::String(video.id().to_string())
            );
            assert_eq!(
                video.interlaced(),
                video.id().starts_with("1080i") || video.id().starts_with("1440i")
            );
            let wide = video.hd().map(|(width, ..)| width);
            if video.id().starts_with("1440") {
                assert_eq!((wide, video.video_width()), (Some(1920), Some(1440)));
            } else {
                assert_eq!(video.video_width(), wide);
            }
        }
        session.execute("disc.setBlurayVideo", &json!({"video": "1440i59.94"}))?;
        let video = session.project.settings.bd_video;
        assert_eq!(video, disccraft_project::BdVideo::Hd1440i59);
        assert_eq!(video.hd(), Some((1920, 1080, 30_000, 1001)));
        // The progressive 1080 formats outside the Blu-ray standard are no longer offered; a project file that
        // has one opens as the standard's format of the same frame rate.
        for (old, now) in [
            ("1080p29.97", "1080i59.94"),
            ("1080p25", "1080i50"),
            ("1080p59.94", "720p59.94"),
            ("1080p50", "720p50"),
        ] {
            assert!(
                session
                    .execute("disc.setBlurayVideo", &json!({"video": old}))
                    .is_err()
            );
            let read: disccraft_project::BdVideo = serde_json::from_value(json!(old))?;
            assert_eq!(read.id(), now);
        }
        Ok(())
    }

    #[test]
    fn flac_lpcm_is_a_separate_blu_ray_option() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        let command = "disc.setBlurayRequireFlacLpcm";
        let initial = serde_json::to_string(&session.project.settings)?;
        assert!(!initial.contains("bdRequireFlacLpcm"));
        assert!(session.execute(command, &json!({"on": true})).is_err());
        session.execute("file.new", &json!({"kind": "bluRay"}))?;
        assert!(session.execute(command, &json!({"on": "yes"})).is_err());
        session.execute(command, &json!({"on": true}))?;
        let saved = serde_json::to_string(&session.project.settings)?;
        let read: disccraft_project::DiscSettings = serde_json::from_str(&saved)?;
        assert!(read.bd_require_flac_lpcm);
        assert!(!read.bd_reject_audio_tail && !read.bd_source_video_only);
        session.execute(command, &json!({"on": false}))?;
        assert!(!session.project.settings.bd_require_flac_lpcm);
        Ok(())
    }

    /// M12.28: the disc's codec is set by its name, kept in the project file (not written while automatic), refused
    /// by an unknown name, and undone.
    #[test]
    fn the_blu_ray_codec_is_set_kept_and_undone() -> Result<(), Box<dyn Error>> {
        use disccraft_project::{BdCodec, BdVideo};
        let mut session = Session::new();
        assert_eq!(session.project.settings.bd_codec, BdCodec::Auto);
        let text = serde_json::to_string(&session.project.settings)?;
        assert!(!text.contains("bdCodec"), "{text}");
        session.execute("disc.setBlurayCodec", &json!({"codec": "h264"}))?;
        assert_eq!(session.project.settings.bd_codec, BdCodec::H264);
        let text = serde_json::to_string(&session.project.settings)?;
        assert!(text.contains("\"bdCodec\":\"h264\""), "{text}");
        let read: disccraft_project::DiscSettings = serde_json::from_str(&text)?;
        assert_eq!(read.bd_codec, BdCodec::H264);
        assert!(
            session
                .execute("disc.setBlurayCodec", &json!({"codec": "vc1"}))
                .is_err()
        );
        // 1080i is MPEG-2 unless the disc asks for H.264; the progressive formats are H.264 unless it asks for
        // MPEG-2 (M10.39).
        assert!(!BdCodec::H264.mpeg2(BdVideo::Hd1080i50));
        assert!(BdCodec::Auto.mpeg2(BdVideo::Hd1080i50));
        assert!(BdCodec::Mpeg2.mpeg2(BdVideo::Hd1080i59));
        assert!(BdCodec::Mpeg2.mpeg2(BdVideo::Hd720p59));
        assert!(!BdCodec::Auto.mpeg2(BdVideo::Hd720p59));
        for codec in BdCodec::ALL {
            assert_eq!(
                serde_json::to_value(codec)?,
                serde_json::Value::String(codec.id().to_string())
            );
        }
        session.execute("edit.undo", &json!({}))?;
        assert_eq!(session.project.settings.bd_codec, BdCodec::Auto);
        Ok(())
    }

    /// M13.11: the ROM content folder is set, counted in the disc's usage, and cleared.
    #[test]
    fn rom_content_is_set_counted_and_cleared() -> Result<(), Box<dyn Error>> {
        let dir = std::env::temp_dir().join(format!("disccraft-romcmd-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("readme.txt"), vec![0_u8; 5000])?;
        let mut session = Session::new();
        let folder = dir.to_string_lossy().into_owned();
        session.execute("disc.setRomContent", &json!({"path": folder}))?;
        assert_eq!(
            session.project.settings.rom_content.as_deref(),
            Some(folder.as_str())
        );
        // Three sectors of data and one for the file's entry.
        let usage = session.execute("disc.usage", &json!({}))?;
        assert_eq!(
            usage.get("romBytes").and_then(serde_json::Value::as_u64),
            Some(4 * 2048)
        );
        assert_eq!(
            usage
                .get("estimatedBytes")
                .and_then(serde_json::Value::as_u64),
            Some(4 * 2048)
        );
        assert!(
            session
                .execute("disc.setRomContent", &json!({"path": dir.join("missing")}))
                .is_err()
        );
        session.execute("disc.setRomContent", &json!({"path": null}))?;
        assert_eq!(session.project.settings.rom_content, None);
        session.execute("edit.undo", &json!({}))?;
        assert_eq!(
            session.project.settings.rom_content.as_deref(),
            Some(folder.as_str())
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// M6.509: the disc label is linked (the project then has changes to save), refused when the file is missing
    /// or not a file, unlinked with null, and the change undoes.
    #[test]
    fn disc_label_is_linked_and_unlinked() -> Result<(), Box<dyn Error>> {
        let dir = std::env::temp_dir().join(format!("disccraft-labelcmd-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let label = dir.join("disc Disc Label.designcraft");
        std::fs::write(&label, b"a label")?;
        let mut session = Session::new();
        assert!(!session.dirty);
        let path = label.to_string_lossy().into_owned();
        session.execute("disc.setLabel", &json!({"path": path}))?;
        assert_eq!(
            session.project.settings.disc_label.as_deref(),
            Some(path.as_str())
        );
        assert!(session.dirty, "a linked label is a change to save");
        for refused in [
            json!({"path": dir.join("missing.designcraft")}),
            json!({"path": dir}),
            json!({"path": 3}),
            json!({"path": "x".repeat(5000)}),
        ] {
            assert!(
                session.execute("disc.setLabel", &refused).is_err(),
                "{refused}"
            );
        }
        assert_eq!(
            session.project.settings.disc_label.as_deref(),
            Some(path.as_str())
        );
        session.execute("disc.setLabel", &json!({"path": null}))?;
        assert_eq!(session.project.settings.disc_label, None);
        session.execute("edit.undo", &json!({}))?;
        assert_eq!(
            session.project.settings.disc_label.as_deref(),
            Some(path.as_str())
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    /// M6.295: Encore's Size ▸ Custom: a size of one's own, from 1 MB to what the disc kind holds in one layer
    /// (a DVD) or four (a BDXL); undone like the others.
    #[test]
    fn a_custom_capacity_is_within_what_the_disc_holds() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        let custom = |bytes: u64| json!({"capacity": {"custom": {"bytes": bytes}}});
        session.execute("disc.setCapacity", &custom(1_400_000_000))?;
        assert_eq!(
            session.project.settings.capacity,
            disccraft_project::Capacity::Custom {
                bytes: 1_400_000_000
            }
        );
        // More than a single-layer DVD is DVD9; nothing is no disc.
        assert!(
            session
                .execute("disc.setCapacity", &custom(5_000_000_000))
                .is_err()
        );
        assert!(session.execute("disc.setCapacity", &custom(0)).is_err());
        session.execute("edit.undo", &json!({}))?;
        assert_eq!(
            session.project.settings.capacity,
            disccraft_project::Capacity::Dvd5
        );
        // A Blu-ray holds more.
        session.execute("disc.setKind", &json!({"kind": "bluRay"}))?;
        session.execute("disc.setCapacity", &custom(5_000_000_000))?;
        assert!(
            session
                .execute("disc.setCapacity", &custom(200_000_000_000))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn name_and_description_are_set_and_undone() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        session.execute("disc.setName", &json!({"name": "  My Disc  "}))?;
        session.execute(
            "disc.setDescription",
            &json!({"description": "line 1\nline 2"}),
        )?;
        assert_eq!(session.project.settings.name, "My Disc");
        assert_eq!(session.project.settings.description, "line 1\nline 2");

        // Too long, or not a string: refused and nothing changes.
        let long = "x".repeat(129);
        assert!(
            session
                .execute("disc.setName", &json!({"name": long}))
                .is_err()
        );
        assert!(
            session
                .execute("disc.setName", &json!({"name": 3}))
                .is_err()
        );
        let long = "x".repeat(4097);
        assert!(
            session
                .execute("disc.setDescription", &json!({"description": long}))
                .is_err()
        );
        assert_eq!(session.project.settings.name, "My Disc");

        session.execute("disc.setAudio", &json!({"track": 3}))?;
        session.execute("disc.setSubtitle", &json!({"track": "off"}))?;
        assert_eq!(session.project.settings.audio_default, Some(3));
        assert_eq!(
            session.project.settings.subtitle_default,
            disccraft_project::SubtitleDefault::Off
        );
        assert!(
            session
                .execute("disc.setAudio", &json!({"track": 9}))
                .is_err()
        );
        assert!(
            session
                .execute("disc.setSubtitle", &json!({"track": "on"}))
                .is_err()
        );
        session.execute("disc.setSubtitle", &json!({"track": 2}))?;
        session.execute("disc.setAudio", &json!({"track": null}))?;
        assert_eq!(session.project.settings.audio_default, None);
        session.undo()?;
        assert_eq!(session.project.settings.audio_default, Some(3));
        session.undo()?;
        session.undo()?;
        session.undo()?;

        session.execute("disc.setUserOps", &json!({"prohibited": ["stop"]}))?;
        assert_eq!(
            session.project.settings.prohibited_ops,
            vec![disccraft_project::UserOp::Stop]
        );
        session.undo()?;
        assert!(session.project.settings.prohibited_ops.is_empty());

        session.undo()?;
        assert_eq!(session.project.settings.description, "");
        session.undo()?;
        assert_eq!(session.project.settings.name, "");
        Ok(())
    }
}
