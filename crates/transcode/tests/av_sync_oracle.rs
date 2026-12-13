//! M6.730: the picture and the sound of a file stay together through DiscCraft, whichever starts first. ffmpeg (the
//! oracle, AGENTS.md rule 9) makes four seconds of black with one white frame at 1.001 s (frame 30 at 29.97) and of
//! silence with a 1 kHz beep from the same moment, and puts them in each container with the sound or the picture
//! starting half a second late (the container's own start times: an MP4 edit list, Matroska block times, transport
//! and program stream time stamps); the codecs' own delays come on top (AAC and MP3 priming, B-frame reordering).
//! [`disccraft_transcode::for_each_frame`] reads the pictures and [`disccraft_transcode::transcode_audio`] the sound,
//! each from the start of the clip, as a disc's title gets them; the beep has to start within 10 ms of the white
//! frame (it does within 3 ms), and the white frame has to be where the clip puts it. The libraries that read the
//! files follow their upstream heads (craft-libs, FilmCraft): a container whose start times stop being honoured
//! fails here. Skipped without ffmpeg.
//!
//! A transport stream whose picture starts late begins at its first picture: the half second of sound before it is
//! left out, and the two stay together.
//!
//! M6.769: so do those of a file cut out of a longer recording without encoding it again, which starts with an open
//! GOP: the B pictures shown before its first I picture refer to pictures that are not there, and cannot be shown.
//! M6.770: and those of a transport stream that starts in the middle of a GOP, as a broadcast recording does.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::{Path, PathBuf};
use std::process::Command;

use disccraft_test_support::{TempDir, ffmpeg, fixtures};

/// The white frame's number at 30000/1001 frames a second (1.001 s).
const FLASH: u64 = 30;

/// Runs ffmpeg with `args` to make `path` (beside it first, then moved into place: another test binary may make it at
/// the same time), unless it is there. One at a time here: the tests share the pieces, and Windows does not move a
/// file over one that is being read.
fn made(ffmpeg: &Path, path: PathBuf, args: &[&str], inputs: &[(Option<&str>, &Path)]) -> PathBuf {
    static MAKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = MAKING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if path.is_file() {
        return path;
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let part = disccraft_test_support::temp_path(&path);
    let mut command = Command::new(ffmpeg);
    command.args(["-v", "error", "-y"]);
    for (offset, input) in inputs {
        if let Some(offset) = offset {
            command.args(["-itsoffset", offset]);
        }
        command.arg("-i").arg(input);
    }
    let status = command.args(args).arg(&part).status().unwrap();
    assert!(status.success(), "ffmpeg could not make {}", path.display());
    disccraft_test_support::into_place(&part, &path).unwrap();
    path
}

/// The four sources: the picture and the sound from the start, and each from half a second in.
struct Pieces {
    picture: PathBuf,
    sound: PathBuf,
    picture_late: PathBuf,
    sound_late: PathBuf,
}

fn pieces(ffmpeg: &Path) -> Pieces {
    let dir = fixtures().join("av-sync");
    let lavfi = |name: &str, graph: &str, filter: &[&str], codec: &[&str]| {
        let path = dir.join(name);
        if path.is_file() {
            return path;
        }
        std::fs::create_dir_all(&dir).unwrap();
        let part = disccraft_test_support::temp_path(&path);
        let status = Command::new(ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", graph])
            .args(filter)
            .args(codec)
            .arg(&part)
            .status()
            .unwrap();
        assert!(status.success(), "ffmpeg could not make {name}");
        disccraft_test_support::into_place(&part, &path).unwrap();
        path
    };
    let picture = lavfi(
        "piece-picture.mkv",
        "color=c=black:s=720x480:r=30000/1001:d=4",
        &["-vf", "drawbox=c=white:t=fill:enable='eq(n,30)'"],
        &["-c:v", "ffv1"],
    );
    let sound = lavfi(
        "piece-sound.wav",
        "sine=frequency=1000:sample_rate=48000:duration=4",
        &["-af", "volume='between(t,1.001,1.101)':eval=frame"],
        &["-c:a", "pcm_s16le"],
    );
    let picture_late = made(
        ffmpeg,
        dir.join("piece-picture-late.mkv"),
        &[
            "-vf",
            "trim=start_frame=15,setpts=PTS-STARTPTS",
            "-c:v",
            "ffv1",
        ],
        &[(None, &picture)],
    );
    let sound_late = made(
        ffmpeg,
        dir.join("piece-sound-late.wav"),
        &[
            "-af",
            "atrim=start=0.5,asetpts=PTS-STARTPTS",
            "-c:a",
            "pcm_s16le",
        ],
        &[(None, &sound)],
    );
    Pieces {
        picture,
        sound,
        picture_late,
        sound_late,
    }
}

/// Which of the two starts half a second late.
#[derive(Clone, Copy)]
enum Late {
    Neither,
    Sound,
    Picture,
}

/// The first sample of the first channel of the 16-bit WAV at `path` louder than a twentieth of full scale.
fn onset(path: &Path) -> Option<usize> {
    let bytes = std::fs::read(path).unwrap();
    let mut at = 12;
    let mut channels = 2_usize;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = at + 8;
        if id == b"fmt " {
            channels = usize::from(u16::from_le_bytes([bytes[body + 2], bytes[body + 3]]));
        } else if id == b"data" {
            let end = body.saturating_add(size).min(bytes.len());
            return bytes[body..end]
                .as_chunks::<2>()
                .0
                .iter()
                .step_by(channels.max(1))
                .position(|sample| i16::from_le_bytes(*sample).unsigned_abs() > 1638);
        }
        at = body + size + (size & 1);
    }
    None
}

/// Makes `name` from the pieces with `late` one starting half a second late, encoded with `encode`, reads it through
/// DiscCraft, and checks that the beep starts with the white frame, the white frame being frame `flash`.
fn check(name: &str, late: Late, encode: &[&str], flash: u64) {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return;
    };
    let pieces = pieces(&ffmpeg);
    let inputs: [(Option<&str>, &Path); 2] = match late {
        Late::Neither => [(None, &pieces.picture), (None, &pieces.sound)],
        Late::Sound => [(None, &pieces.picture), (Some("0.5"), &pieces.sound_late)],
        Late::Picture => [
            (Some("0.5005"), &pieces.picture_late),
            (None, &pieces.sound),
        ],
    };
    let input = made(
        &ffmpeg,
        fixtures().join("av-sync").join(name),
        encode,
        &inputs,
    );
    compare(&input, name, Some(flash));
}

/// Makes a file of the pieces encoded with `encode` (open GOPs of 12 frames), cuts it at the key picture nearest
/// before 0.6 s as a lossless cutter does, as `name` (in the format of `format`), and checks it as [`check`] does.
fn check_cut(name: &str, encode: &[&str], format: &str, flash: u64) {
    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return;
    };
    let pieces = pieces(&ffmpeg);
    let dir = fixtures().join("av-sync");
    let whole = made(
        &ffmpeg,
        dir.join(format!("whole-{name}")),
        &[encode, &["-c:a", "ac3", "-b:a", "192k", "-f", format]].concat(),
        &[(None, &pieces.picture), (None, &pieces.sound)],
    );
    let cut = dir.join(name);
    if !cut.is_file() {
        let part = disccraft_test_support::temp_path(&cut);
        let status = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-ss", "0.6", "-i"])
            .arg(&whole)
            .args(["-c", "copy", "-f", format])
            .arg(&part)
            .status()
            .unwrap();
        assert!(status.success(), "ffmpeg could not cut {name}");
        disccraft_test_support::into_place(&part, &cut).unwrap();
    }
    compare(&cut, name, Some(flash));
}

/// Makes a transport stream of the pieces encoded with `encode` (open GOPs of 12 frames), takes the packets from the
/// middle of its 18th coded picture on as a recorder does, as `name`, and checks it as [`check`] does.
fn check_middle(name: &str, encode: &[&str]) {
    /// A transport packet.
    const PACKET: usize = 188;
    /// ffmpeg's first stream: the picture.
    const PICTURE_PID: u16 = 0x100;

    let Some(ffmpeg) = ffmpeg() else {
        println!("skipped: ffmpeg not found");
        return;
    };
    let pieces = pieces(&ffmpeg);
    let dir = fixtures().join("av-sync");
    let whole = made(
        &ffmpeg,
        dir.join(format!("whole-{name}")),
        &[encode, &["-c:a", "ac3", "-b:a", "192k", "-f", "mpegts"]].concat(),
        &[(None, &pieces.picture), (None, &pieces.sound)],
    );
    let bytes = std::fs::read(whole).unwrap();
    let (packets, _) = bytes.as_chunks::<PACKET>();
    let start = packets
        .iter()
        .enumerate()
        .filter(|(_, packet)| {
            let pid = u16::from_be_bytes([packet[1] & 0x1F, packet[2]]);
            packet[1] & 0x40 != 0 && pid == PICTURE_PID
        })
        .nth(17)
        .unwrap()
        .0;
    let temp = TempDir::new("av-sync-middle").unwrap();
    let cut = temp.join(name);
    std::fs::write(&cut, packets[start + 1..].as_flattened()).unwrap();
    compare(&cut, name, None);
}

/// Reads `input` through DiscCraft and checks that the beep starts with the white frame, frame `flash` when given.
fn compare(input: &Path, name: &str, flash: Option<u64>) {
    let mut brightest = (0_u64, None);
    disccraft_transcode::for_each_frame(
        input,
        disccraft_transcode::Standard::Ntsc,
        90,
        false,
        &mut |index, frame| {
            let sum: u64 = frame.iter().map(|&value| u64::from(value)).sum();
            if sum > brightest.0 {
                brightest = (sum, Some(index));
            }
            Ok(())
        },
    )
    .unwrap();
    let white = brightest.1.expect("a white frame");
    let dir = TempDir::new("av-sync").unwrap();
    let wav = dir.join("sound.wav");
    disccraft_transcode::transcode_audio(input, &wav, None).unwrap();
    let beep = onset(&wav).expect("a beep") as f64 / 48_000.0;
    let seen = white as f64 * 1001.0 / 30_000.0;
    println!(
        "{name}: white frame {white} ({seen:.4} s), beep {beep:.4} s, {:+.1} ms",
        (beep - seen) * 1000.0
    );
    if let Some(flash) = flash {
        assert_eq!(white, flash, "{name}: the white frame");
    }
    assert!(
        (beep - seen).abs() <= 0.010,
        "{name}: the beep at {beep:.4} s, the white frame at {seen:.4} s"
    );
}

/// One test a file: `name`, which starts late, ffmpeg's codec and format arguments, the white frame's number.
macro_rules! oracle {
    ($($test:ident: $name:literal, $late:ident, [$($arg:literal),*], $flash:expr;)*) => {
        $(
            #[test]
            fn $test() {
                check($name, Late::$late, &[$($arg),*], $flash);
            }
        )*
    };
}

oracle! {
    mp4: "plain.mp4", Neither, ["-c:v", "libx264", "-crf", "18", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"], FLASH;
    mp4_sound_late: "sound-late.mp4", Sound, ["-c:v", "libx264", "-crf", "18", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"], FLASH;
    mp4_mp3_sound_late: "mp3-sound-late.mp4", Sound, ["-c:v", "libx264", "-crf", "18", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "libmp3lame", "-b:a", "192k"], FLASH;
    mp4_picture_late: "picture-late.mp4", Picture, ["-c:v", "libx264", "-crf", "18", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"], FLASH;
    mov_sound_late: "sound-late.mov", Sound, ["-c:v", "libx264", "-crf", "18", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "pcm_s16le"], FLASH;
    mov_picture_late: "picture-late.mov", Picture, ["-c:v", "libx264", "-crf", "18", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "pcm_s16le"], FLASH;
    mkv: "plain.mkv", Neither, ["-c:v", "libx264", "-crf", "18", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"], FLASH;
    mkv_sound_late: "sound-late.mkv", Sound, ["-c:v", "libx264", "-crf", "18", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "ac3", "-b:a", "192k"], FLASH;
    mkv_picture_late: "picture-late.mkv", Picture, ["-c:v", "libx264", "-crf", "18", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "ac3", "-b:a", "192k"], FLASH;
    webm_sound_late: "sound-late.webm", Sound, ["-c:v", "libvpx-vp9", "-crf", "30", "-b:v", "0", "-c:a", "libopus", "-b:a", "128k"], FLASH;
    ts: "plain.ts", Neither, ["-c:v", "libx264", "-crf", "18", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "ac3", "-b:a", "192k", "-f", "mpegts"], FLASH;
    ts_sound_late: "sound-late.ts", Sound, ["-c:v", "libx264", "-crf", "18", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "ac3", "-b:a", "192k", "-f", "mpegts"], FLASH;
    ts_picture_late: "picture-late.ts", Picture, ["-c:v", "libx264", "-crf", "18", "-bf", "3", "-g", "30", "-pix_fmt", "yuv420p", "-c:a", "mp2", "-b:a", "192k", "-f", "mpegts"], FLASH - 15;
    program_stream_sound_late: "sound-late.mpg", Sound, ["-c:v", "mpeg2video", "-b:v", "6M", "-bf", "2", "-g", "15", "-c:a", "mp2", "-b:a", "192k", "-f", "vob"], FLASH;
    program_stream_picture_late: "picture-late.mpg", Picture, ["-c:v", "mpeg2video", "-b:v", "6M", "-bf", "2", "-g", "15", "-c:a", "ac3", "-b:a", "192k", "-f", "vob"], FLASH;
}

/// The white frame, 30 of the whole, is 8 from the cut's first time: that of the first of the two B pictures before
/// the I picture (frame 24 of the whole), which are left out and their time given to the I picture.
const CUT_FLASH: u64 = 8;

/// Open GOPs of 12 frames with two B pictures, H.264 and MPEG-2.
const OPEN_H264: [&str; 8] = [
    "-c:v",
    "libx264",
    "-crf",
    "18",
    "-pix_fmt",
    "yuv420p",
    "-x264-params",
    "open-gop=1:bframes=2:b-adapt=0:keyint=12:min-keyint=12:scenecut=0",
];
const OPEN_MPEG2: [&str; 10] = [
    "-c:v",
    "mpeg2video",
    "-b:v",
    "6M",
    "-bf",
    "2",
    "-g",
    "12",
    "-sc_threshold",
    "1000000000",
];

#[test]
fn ts_h264_cut_at_an_open_gop() {
    check_cut("cut-open-gop.ts", &OPEN_H264, "mpegts", CUT_FLASH);
}

#[test]
fn ts_mpeg2_cut_at_an_open_gop() {
    check_cut("cut-open-gop-mpeg2.ts", &OPEN_MPEG2, "mpegts", CUT_FLASH);
}

#[test]
fn program_stream_cut_at_an_open_gop() {
    check_cut("cut-open-gop.mpg", &OPEN_MPEG2, "vob", CUT_FLASH);
}

#[test]
fn ts_h264_from_the_middle_of_a_gop() {
    check_middle("middle.ts", &OPEN_H264);
}

#[test]
fn ts_mpeg2_from_the_middle_of_a_gop() {
    check_middle("middle-mpeg2.ts", &OPEN_MPEG2);
}
