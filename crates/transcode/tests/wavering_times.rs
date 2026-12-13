//! M6.854: a stream whose sound frames have times that waver (some programs write them up to 60 ms off in turn) though
//! the sound has no gap: read from the stream, it is the sound of its frames one after the other, as it is where a disc
//! gets it undecoded (M6.826). It was cut and silent by those times, up to all along. ffmpeg makes the files; skipped
//! without it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_test_support::TempDir;
use disccraft_transcode::{AudioReader, stream_was_misplayed};

/// The left channel of the ten seconds of `path`, at 48 kHz.
fn heard(path: &std::path::Path) -> Vec<f32> {
    let samples = AudioReader::open(path)
        .unwrap()
        .read_stereo(0, 480_000, 48_000)
        .unwrap();
    samples.iter().step_by(2).copied().collect()
}

/// The transport stream `bytes` with the time of each packet of its sound (ISO/IEC 13818-1 2.4.3.6) moved by the next of
/// `by` (90 kHz).
fn with_times_moved(mut bytes: Vec<u8>, by: &[i64]) -> Vec<u8> {
    let mut moved = by.iter().cycle();
    for packet in bytes.as_chunks_mut::<188>().0 {
        let starts = packet[1] & 0x40 != 0;
        let adaptation = if packet[3] & 0x20 != 0 {
            1 + usize::from(packet[4])
        } else {
            0
        };
        let head = 4 + adaptation;
        if !starts || packet.get(head..head + 3) != Some(&[0, 0, 1]) {
            continue;
        }
        let is_sound = matches!(packet[head + 3], 0xbd | 0xc0..=0xdf | 0xfd);
        if !is_sound || packet[head + 7] & 0x80 == 0 {
            continue;
        }
        let at = &mut packet[head + 9..head + 14];
        let bits = |byte: u8, mask: u8, shift: u32| i64::from(byte & mask) >> 1 << shift;
        let time = bits(at[0], 0x0e, 30)
            | i64::from(at[1]) << 22
            | bits(at[2], 0xfe, 15)
            | i64::from(at[3]) << 7
            | bits(at[4], 0xfe, 0);
        let time = time + moved.next().unwrap();
        at[0] = at[0] & 0xf1 | (time >> 29) as u8 & 0x0e;
        at[1] = (time >> 22) as u8;
        at[2] = (time >> 14) as u8 | 1;
        at[3] = (time >> 7) as u8;
        at[4] = (time << 1) as u8 | 1;
    }
    bytes
}

#[test]
fn sound_without_a_gap_is_whole() {
    let Some(ffmpeg) = disccraft_test_support::ffmpeg() else {
        eprintln!("skipped: no ffmpeg");
        return;
    };
    let dir = TempDir::new("wavering").unwrap();
    for (codec, kind) in [("ac3", "ac3"), ("mp2", "mp2"), ("aac", "aac")] {
        let run = |arguments: &[&str], out: &std::path::Path| {
            let status = std::process::Command::new(&ffmpeg)
                .args(["-v", "error", "-y"])
                .args(arguments)
                .arg(out)
                .status()
                .unwrap();
            assert!(status.success(), "{}", out.display());
        };
        let stream = dir.join(format!("{kind}.ts"));
        let picture = "testsrc2=s=352x288:r=25:d=10";
        let noise = "anoisesrc=r=48000:d=10:a=0.2:seed=5";
        let mut arguments = vec!["-f", "lavfi", "-i", picture, "-f", "lavfi", "-i", noise];
        arguments.extend([
            "-c:v",
            "mpeg2video",
            "-ac",
            "2",
            "-c:a",
            codec,
            "-b:a",
            "256k",
        ]);
        run(&arguments, &stream);
        let frames = dir.join(format!("frames.{kind}"));
        let from = stream.to_str().unwrap();
        run(&["-i", from, "-map", "0:a", "-c", "copy"], &frames);
        assert!(!stream_was_misplayed(&stream), "{kind}: as it is");

        let wavering = dir.join(format!("{kind}-wavering.ts"));
        let bytes = std::fs::read(&stream).unwrap();
        let by = [0, 1_800, -1_500, 3_600, -2_700, 900, -3_600, 2_400];
        std::fs::write(&wavering, with_times_moved(bytes, &by)).unwrap();
        assert!(stream_was_misplayed(&wavering), "{kind}: wavering");
        let (found, whole) = (heard(&wavering), heard(&frames));
        // It starts with the video, up to 60 ms of it and more earlier or later: how many samples in.
        let off = |from: usize, length: usize, ahead: usize| -> f32 {
            (from..from + length)
                .map(|at| (found[at + 7_200] - whole[at + ahead]).abs())
                .fold(0.0, f32::max)
        };
        let ahead = (0..14_400)
            .find(|ahead| off(100_000, 400, *ahead) < 1e-3)
            .unwrap_or_else(|| panic!("{kind}: not the sound of its frames"));
        let most = off(4_800, 450_000, ahead);
        assert!(most < 1e-3, "{kind}: {most} off at {ahead}");
    }
}
