use std::{fs, io::{BufReader, BufWriter, Write, Error, ErrorKind}, path::{Path, PathBuf}};
use disccraft_bdmv::clpi::{read_clpi, write_clpi, EpEntry};
use disccraft_m2tsmux::{EsInput, EsUnit, MuxConfig, StreamKind, VIDEO_PID, PMT_PID, PCR_PID, hd_audio_units, pes_payloads, mux_m2ts};
use disccraft_udf::tree::{TreeFile, write_udf250_iso_with_dirs};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let root = PathBuf::from(args.next().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "missing test BDMV root"))?);
    let work = PathBuf::from(args.next().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "missing test output directory"))?);
    fs::create_dir(&work)?;
    let original = root.join("BDMV/STREAM/00001.m2ts");
    let original_clpi = root.join("BDMV/CLIPINF/00001.clpi");
    let mut clip = read_clpi(&fs::read(original_clpi)?)?;
    let pts = u64::from(clip.presentation_start) * 2;
    // The test video is short 720p23.976 AVC without picture reordering. Its first PES starts at its declared origin.
    let video = pes_payloads(&fs::read(&original)?, VIDEO_PID)?;
    if video.is_empty() || video.len() > 60 { return Err(Error::new(ErrorKind::InvalidInput, "unexpected test video length").into()); }
    let mut inputs = vec![EsInput { pid: VIDEO_PID, kind: StreamKind::H264Video, units: video.into_iter().enumerate().map(|(index, data)| {
        let t = pts + ((index as u64) * 90_000 * 1001 + 12_000) / 24_000;
        EsUnit { pts: t, dts: t, data, stream_id_extension: None, random_access: index == 0 }
    }).collect() }];
    for (pid, kind) in [(0x1100, StreamKind::TrueHd), (0x1101, StreamKind::DtsHdMa)] {
        let units = hd_audio_units(BufReader::new(fs::File::open(&original)?), pid, kind)?;
        inputs.push(EsInput { pid, kind, units });
    }
    let remux = work.join("00001.m2ts");
    let mut file = BufWriter::new(fs::File::create(&remux)?);
    let layout = mux_m2ts(&inputs, &MuxConfig::default(), &mut file)?;
    file.flush()?;
    drop(file);
    assert_eq!(layout.late_packets, 0);
    for stream in inputs.iter().skip(1) {
        let decoded = hd_audio_units(BufReader::new(fs::File::open(&remux)?), stream.pid, stream.kind)?;
        assert_eq!(decoded, stream.units);
    }
    clip.ts_recording_rate = MuxConfig::default().mux_rate / 8;
    clip.source_packets = layout.source_packets;
    clip.pmt_pid = PMT_PID;
    clip.pcr_pid = PCR_PID;
    clip.ep_pid = layout.ep_pid;
    clip.ep_map = layout.ep_map.iter().map(|entry| EpEntry { pts: entry.pts, spn: entry.spn }).collect();
    let new_clpi = work.join("00001.clpi");
    fs::write(&new_clpi, write_clpi(&clip)?)?;
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    collect(&root, &root.join("BDMV"), &mut files, &mut dirs)?;
    for file in &mut files {
        match file.path.as_str() {
            "BDMV/STREAM/00001.m2ts" => file.source = remux.clone(),
            "BDMV/CLIPINF/00001.clpi" | "BDMV/BACKUP/CLIPINF/00001.clpi" => file.source = new_clpi.clone(),
            _ => {}
        }
    }
    let iso = work.join("native-audio.iso");
    let report = write_udf250_iso_with_dirs(&files, &dirs, "HD_AUDIO_TEST", &iso, 1_798_000_000)?;
    println!("{} sectors at {}", report.sectors, iso.display());
    Ok(())
}

fn collect(root: &Path, folder: &Path, files: &mut Vec<TreeFile>, dirs: &mut Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    let path = folder.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
    dirs.push(path);
    for child in fs::read_dir(folder)? {
        let child = child?;
        let path = child.path();
        if child.file_type()?.is_dir() {
            collect(root, &path, files, dirs)?;
        } else if child.file_type()?.is_file() {
            let name = path.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
            files.push(TreeFile { path: name, source: path });
        }
    }
    Ok(())
}
