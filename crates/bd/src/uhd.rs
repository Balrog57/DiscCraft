//! UHD-compatible transport stream remux through the user-selected tsMuxeR.
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

/// Dynamic HDR format carried by the source title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hdr {
    /// A disc-compatible Dolby Vision base layer and enhancement layer.
    DolbyVision,
    /// An HDR10 base stream with HDR10+ dynamic metadata.
    Hdr10Plus,
}

impl Hdr {
    /// Whether a prepared playlist item signals the selected HDR format.
    #[must_use]
    pub fn matches(self, item: &disccraft_bdmv::outline::OutlineItem) -> bool {
        item.video.is_some_and(|video| {
            video.coding == 0x24
                && video.format_and_rate >> 4 == 8
                && video.hevc_attributes == Some(0x12)
                && match self {
                    Self::Hdr10Plus => {
                        video.hdr10_plus_flag == Some(true) && item.dolby_vision_layers == 0
                    }
                    Self::DolbyVision => {
                        video.hdr10_plus_flag == Some(false) && item.dolby_vision_layers == 1
                    }
                }
        })
    }
}

/// Write one UHD title to a staged BDMV folder or ISO. The caller owns the staging directory.
pub fn remux(
    source: &Path,
    output: &Path,
    meta: &Path,
    tsmuxer: &Path,
    hdr: Hdr,
) -> Result<(), String> {
    let source = std::path::absolute(source).map_err(|e| format!("source: {e}"))?;
    let tsmuxer = std::path::absolute(tsmuxer).map_err(|e| e.to_string())?;
    if !source.is_file()
        || !source
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("m2ts"))
    {
        return Err("Select an unencrypted, UHD-compatible M2TS file".to_owned());
    }
    let path = source
        .to_str()
        .ok_or_else(|| "the source path is not UTF-8".to_owned())?;
    if path.contains(['"', '\n', '\r']) {
        return Err("the source path contains a quote or a line break".to_owned());
    }
    let probe = muxer_command(&tsmuxer)
        .arg(path)
        .output()
        .map_err(|e| format!("tsMuxeR: {e}"))?;
    if !probe.status.success() {
        return Err(format!(
            "tsMuxeR could not inspect the source: {}",
            String::from_utf8_lossy(&probe.stderr)
        ));
    }
    let tracks = track_lines(&String::from_utf8_lossy(&probe.stdout), path, hdr)?;
    let manifest = format!(
        "MUXOPT --blu-ray-v3 --vbr --no-pcr-on-video-pid --new-audio-pes --mplsOffset=1 --m2tsOffset=1\n{tracks}"
    );
    fs::write(meta, manifest).map_err(|e| e.to_string())?;
    let log_path = meta.with_extension("log");
    let log = fs::File::create(&log_path).map_err(|e| format!("tsMuxeR log: {e}"))?;
    let stderr = log.try_clone().map_err(|e| format!("tsMuxeR log: {e}"))?;
    let mut child = muxer_command(&tsmuxer)
        .arg(meta)
        .arg(output)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(stderr)
        .spawn()
        .map_err(|e| format!("tsMuxeR: {e}"))?;
    loop {
        if let Some(status) = child.try_wait().map_err(|e| format!("tsMuxeR: {e}"))? {
            if status.success() {
                return Ok(());
            }
            let bytes = fs::read(&log_path).unwrap_or_default();
            let tail = &bytes[bytes.len().saturating_sub(8192)..];
            return Err(format!(
                "UHD remux failed: {}",
                String::from_utf8_lossy(tail)
            ));
        }
        if disccraft_transcode::stop_requested() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(disccraft_transcode::STOPPED.to_owned());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn muxer_command(program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn track_lines(probe: &str, path: &str, hdr: Hdr) -> Result<String, String> {
    let mut tracks = String::new();
    let mut ids = Vec::new();
    let mut base = 0;
    let mut video = 0;
    for block in probe.split("Track ID:").skip(1) {
        let mut lines = block.lines().map(str::trim);
        let pid = lines
            .next()
            .and_then(|line| line.parse::<u16>().ok())
            .filter(|pid| (1..0x1FFF).contains(pid))
            .ok_or_else(|| "tsMuxeR reported an invalid track ID".to_owned())?;
        if ids.contains(&pid) {
            return Err(format!("tsMuxeR reported duplicate track {pid}"));
        }
        ids.push(pid);
        let codec = lines
            .find_map(|line| line.strip_prefix("Stream ID:"))
            .map(str::trim)
            .ok_or_else(|| format!("tsMuxeR did not describe track {pid}"))?;
        match codec {
            "V_MPEGH/ISO/HEVC" => {
                video += 1;
                if lines
                    .clone()
                    .any(|line| line.contains("Resolution: 3840:2160p") && line.contains("Main10"))
                {
                    if video != 1 {
                        return Err(
                            "the 2160p base layer must precede its enhancement layer".to_owned()
                        );
                    }
                    base += 1;
                }
            }
            "A_AC3" | "A_DTS" | "A_LPCM" | "A_EAC3" | "S_HDMV/PGS" => {}
            _ => {
                return Err(format!(
                    "track {pid}: {codec} cannot be copied to this UHD disc"
                ));
            }
        }
        let mut language = lines
            .find_map(|line| line.strip_prefix("Stream lang:"))
            .map(str::trim);
        if !language.is_some_and(|code| {
            code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_alphabetic())
        }) {
            language = None;
        }
        use std::fmt::Write as _;
        write!(tracks, "{codec}, \"{path}\", track={pid}").map_err(|e| e.to_string())?;
        if let Some(code) = language {
            write!(tracks, ", lang={code}").map_err(|e| e.to_string())?;
        }
        tracks.push('\n');
    }
    let expected = match hdr {
        Hdr::DolbyVision => 2,
        Hdr::Hdr10Plus => 1,
    };
    if base != 1 || video != expected {
        return Err("the source does not have the 2160p Main 10 base and layer count required for the selected HDR format".to_owned());
    }
    Ok(tracks)
}

#[cfg(test)]
mod tests {
    use super::{Hdr, track_lines};

    #[test]
    fn copies_both_dolby_vision_layers_and_preserves_audio_order() -> Result<(), String> {
        let source = "Track ID: 4113\nStream ID: V_MPEGH/ISO/HEVC\nStream info: Main10 Resolution: 3840:2160p\n\
                      Track ID: 4117\nStream ID: V_MPEGH/ISO/HEVC\nStream info: Main10 Resolution: 1920:1080p\n\
                      Track ID: 4352\nStream ID: A_AC3\nStream lang: eng\n\
                      Track ID: 4353\nStream ID: A_DTS\nStream lang: fra\n";
        let tracks = track_lines(source, "my title.m2ts", Hdr::DolbyVision)?;
        assert_eq!(
            tracks.lines().collect::<Vec<_>>(),
            [
                "V_MPEGH/ISO/HEVC, \"my title.m2ts\", track=4113",
                "V_MPEGH/ISO/HEVC, \"my title.m2ts\", track=4117",
                "A_AC3, \"my title.m2ts\", track=4352, lang=eng",
                "A_DTS, \"my title.m2ts\", track=4353, lang=fra",
            ]
        );
        assert!(track_lines(source, "my title.m2ts", Hdr::Hdr10Plus).is_err());
        Ok(())
    }
}

/// Settings selected explicitly for this build. The executable is never loaded from a project file.
#[derive(Clone, Debug)]
pub struct ProjectExport {
    /// HDR format to preserve and verify.
    pub hdr: Hdr,
    /// Path to a locally installed, UHD-capable tsMuxeR executable.
    pub tsmuxer: std::path::PathBuf,
}

pub(crate) struct PreparedMetadata {
    pub(crate) index: Vec<u8>,
    pub(crate) playlist: Vec<u8>,
}

use crate::{
    BdError, BdTitleReport, BuildOutput, BuiltClip, Directories, PendingPopup, add_total, invalid,
    io_error, pages, popup_pages_for_timeline, push_timeline_nav, record_title_files, uo,
};
use disccraft_bdmv::{mpls, outline::read_outline};
use disccraft_project::Project;

pub(crate) fn prepare_project(
    project: &Project,
    options: &ProjectExport,
    out_dir: &Path,
    dirs: &Directories,
    output: &mut BuildOutput,
    progress: &mut dyn FnMut(&str, f32),
) -> Result<Vec<PendingPopup>, BdError> {
    let bad = |message: &str| BdError::Unsupported(message.to_owned());
    let mut timelines = project.timelines.values();
    let timeline = timelines
        .next()
        .ok_or_else(|| bad("UHD needs a timeline"))?;
    if timelines.next().is_some()
        || !project.slideshows.is_empty()
        || !project.chapter_playlists.is_empty()
        || !timeline.more_video.is_empty()
        || timeline
            .video_trims
            .iter()
            .any(|trim| trim.start != 0 || trim.end.is_some())
        || timeline.video_gaps.iter().any(|gap| *gap != 0)
        || !timeline.subtitles.is_empty()
        || timeline.audio.iter().any(|track| {
            track.asset != timeline.video
                || track.start != 0
                || track.trim_start != 0
                || track.trim_end.is_some()
                || !track.more.is_empty()
        })
    {
        return Err(bad(
            "UHD needs one whole M2TS timeline with its embedded tracks, without extra subtitle assets, slideshows or chapter playlists",
        ));
    }
    let asset = project
        .assets
        .get(&timeline.video)
        .ok_or_else(|| bad("UHD needs an M2TS video asset"))?;
    let source = asset.media_file();
    let stage = Stage::new(out_dir)?;
    let disc = stage.0.join("disc");
    progress(&asset.name, 0.0);
    remux(
        &source,
        &disc,
        &stage.0.join("title.meta"),
        &options.tsmuxer,
        options.hdr,
    )
    .map_err(BdError::Prepare)?;
    if disccraft_transcode::stop_requested() {
        return Err(BdError::Prepare(disccraft_transcode::STOPPED.to_owned()));
    }
    let bdmv = disc.join("BDMV");
    let from = |relative: &str| {
        let path = bdmv.join(relative);
        fs::read(&path).map_err(|error| io_error(&path, error))
    };
    let playlist = from("PLAYLIST/00001.mpls")?;
    let outline = read_outline(&playlist).map_err(|error| BdError::Bdmv(error.to_string()))?;
    let [item] = outline.items.as_slice() else {
        return Err(bad("tsMuxeR did not produce one UHD title clip"));
    };
    let supported_subpaths = match options.hdr {
        Hdr::DolbyVision => {
            matches!(outline.sub_paths.as_slice(), [path] if path.kind == 10 && path.clip == item.clip)
        }
        Hdr::Hdr10Plus => outline.sub_paths.is_empty(),
    };
    if outline.version != "0300"
        || !supported_subpaths
        || item.clip != "00001"
        || !options.hdr.matches(item)
        || item.in_time >= item.out_time
        || item.multi_angle
    {
        return Err(bad(
            "tsMuxeR did not produce the expected Ultra HD playlist and HDR signalling",
        ));
    }
    let marks = timeline
        .chapters
        .iter()
        .map(|chapter| {
            let delta = u32::try_from(disccraft_dvd::ticks_to_27m(chapter.time) / 600)
                .map_err(|_| invalid("invalid UHD chapter time"))?;
            item.in_time
                .checked_add(delta)
                .filter(|time| *time < item.out_time)
                .ok_or_else(|| invalid("chapter is outside the UHD clip"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let move_file = |relative: &str, target: &Path| {
        let source = bdmv.join(relative);
        let size = crate::file_size(&source)?;
        fs::rename(source, target).map_err(|error| io_error(target, error))?;
        Ok::<u64, BdError>(size)
    };
    let video_bytes = move_file("STREAM/00001.m2ts", &dirs.stream.join("00001.m2ts"))?;
    let clpi_bytes = move_file("CLIPINF/00001.clpi", &dirs.clipinf.join("00001.clpi"))?;
    let built = BuiltClip {
        play_item: mpls::PlayItem {
            clip: *b"00001",
            in_time: item.in_time,
            out_time: item.out_time,
            ..Default::default()
        },
        marks,
        bytes: video_bytes
            .checked_add(clpi_bytes)
            .ok_or_else(|| invalid("clip size overflow"))?,
        duration_90k: u64::from(item.length()) * 2,
        entry_points: Vec::new(),
    };
    output.uhd = Some(PreparedMetadata {
        index: from("index.bdmv")?,
        playlist,
    });
    add_total(output, built.bytes)?;
    let _ = output.title_uo.insert(
        1,
        uo::uo_mask(&[&timeline.prohibited_ops, &project.settings.prohibited_ops]),
    );
    let popup_groups = pages::popup_page_groups(project);
    let mut pending = Vec::new();
    if let Some(pages) = popup_pages_for_timeline(project, timeline, &popup_groups) {
        pending.push(PendingPopup {
            number: 1,
            built: built.clone(),
            pages,
        });
    } else {
        record_title_files(dirs, output, 1, &built, None)?;
    }
    output.reports.push(BdTitleReport {
        title: 1,
        playlist: 1,
        chapters: built.marks.len(),
        duration_90k: built.duration_90k,
    });
    push_timeline_nav(project, timeline, 1, output);
    output.built.push(built);
    progress(&asset.name, 1.0);
    Ok(pending)
}

struct Stage(std::path::PathBuf);

impl Stage {
    fn new(parent: &Path) -> Result<Self, BdError> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| BdError::Prepare(e.to_string()))?
            .as_nanos();
        let path = parent.join(format!(".uhd-{}-{nonce}", std::process::id()));
        fs::create_dir(&path).map_err(|e| io_error(&path, e))?;
        Ok(Self(path))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
