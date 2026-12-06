//! Single-title UHD remux for an already compatible, unencrypted M2TS source.

use disccraft_bdmv::outline::read_outline;
use disccraft_udf::browse::{ImageSource, list_files};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy)]
pub(crate) enum Hdr {
    DolbyVision,
    Hdr10Plus,
}

/// The remux keeps the original HEVC and audio packets. An explicit tsMuxeR path opts into the external muxer.
pub(crate) fn export(source: &Path, output: &Path, tsmuxer: &Path, hdr: Hdr) -> Result<(), String> {
    let source = std::path::absolute(source).map_err(|e| format!("source: {e}"))?;
    let output = std::path::absolute(output).map_err(|e| e.to_string())?;
    let tsmuxer = std::path::absolute(tsmuxer).map_err(|e| e.to_string())?;
    if !source.is_file()
        || !source
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("m2ts"))
    {
        return Err("Select an unencrypted, UHD-compatible M2TS file".to_owned());
    }
    if !output
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("iso"))
        || output.exists()
    {
        return Err("Choose an ISO file that does not already exist".to_owned());
    }
    let path = source
        .to_str()
        .ok_or_else(|| "the source path is not UTF-8".to_owned())?;
    if path.contains(['"', '\n', '\r']) {
        return Err("the source path contains a quote or a line break".to_owned());
    }
    let probe = Command::new(&tsmuxer)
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
    let parent = output
        .parent()
        .ok_or_else(|| "the ISO has no parent directory".to_owned())?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let work_path = parent.join(format!(".disccraft-uhd-{}-{nonce}", std::process::id()));
    fs::create_dir(&work_path).map_err(|e| e.to_string())?;
    let work = Work(work_path);
    let meta = work.0.join("title.meta");
    let image = work.0.join("disc.iso");
    let manifest = format!(
        "MUXOPT --blu-ray-v3 --vbr --no-pcr-on-video-pid --new-audio-pes --mplsOffset=1 --m2tsOffset=1\n{tracks}"
    );
    fs::write(&meta, manifest).map_err(|e| e.to_string())?;
    let result = Command::new(tsmuxer)
        .arg(&meta)
        .arg(&image)
        .output()
        .map_err(|e| format!("tsMuxeR: {e}"))?;
    if !result.status.success() {
        return Err(format!(
            "UHD remux failed: {}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    verify(&image, hdr)?;
    publish(&image, &output)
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

fn verify(path: &Path, hdr: Hdr) -> Result<(), String> {
    let image = ImageSource::open(&[path.to_path_buf()]).map_err(|e| e.to_string())?;
    let files = list_files(&image).map_err(|e| e.to_string())?;
    for key in [
        "BDMV/index.bdmv",
        "BDMV/MovieObject.bdmv",
        "BDMV/STREAM/00001.m2ts",
        "BDMV/CLIPINF/00001.clpi",
    ] {
        if !files.iter().any(|file| file.path == key && file.size > 0) {
            return Err(format!("UHD image has no {key}"));
        }
    }
    let playlist = files
        .iter()
        .find(|file| file.path == "BDMV/PLAYLIST/00001.mpls")
        .ok_or_else(|| "UHD image has no title playlist".to_owned())?;
    let data = playlist
        .read_all(&image, 4 * 1024 * 1024)
        .map_err(|e| e.to_string())?;
    let outline = read_outline(&data).map_err(|e| e.to_string())?;
    let valid = outline.version == "0300"
        && outline
            .items
            .first()
            .and_then(|item| Some((item.video?, item.dolby_vision_layers)))
            .is_some_and(|(video, layers)| {
                video.coding == 0x24
                    && video.format_and_rate >> 4 == 8
                    && match hdr {
                        Hdr::Hdr10Plus => video.hdr10_plus_flag == Some(true) && layers == 0,
                        // The primary stream remains the HDR base of a dual-layer Dolby Vision source.
                        Hdr::DolbyVision => {
                            video.hevc_attributes == Some(0x12)
                                && video.hdr10_plus_flag == Some(false)
                                && layers == 1
                        }
                    }
            });
    if valid {
        Ok(())
    } else {
        Err("muxed image does not have the requested UHD playlist attributes".to_owned())
    }
}

fn publish(staged: &Path, output: &Path) -> Result<(), String> {
    if fs::hard_link(staged, output).is_ok() {
        return Ok(());
    }
    let mut source = File::open(staged).map_err(|e| e.to_string())?;
    let mut target = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output)
        .map_err(|e| e.to_string())?;
    let result = std::io::copy(&mut source, &mut target).and_then(|_| target.sync_all());
    drop(target);
    if let Err(error) = result {
        let _ = fs::remove_file(output);
        return Err(error.to_string());
    }
    Ok(())
}

struct Work(PathBuf);

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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
