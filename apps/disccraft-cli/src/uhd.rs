//! Single-title UHD remux for an already compatible, unencrypted M2TS source.

use disccraft_bdmv::outline::read_outline;
use disccraft_build::uhd::{Hdr, remux};
use disccraft_udf::browse::{ImageSource, list_files};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The remux keeps the original HEVC and audio packets. An explicit tsMuxeR path opts into the external muxer.
pub(crate) fn export(source: &Path, output: &Path, tsmuxer: &Path, hdr: Hdr) -> Result<(), String> {
    let output = std::path::absolute(output).map_err(|e| e.to_string())?;
    if !output
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("iso"))
        || output.exists()
    {
        return Err("Choose an ISO file that does not already exist".to_owned());
    }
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
    remux(source, &image, &meta, tsmuxer, hdr)?;
    verify(&image, hdr)?;
    publish(&image, &output)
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
    let valid =
        outline.version == "0300" && outline.items.first().is_some_and(|item| hdr.matches(item));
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
