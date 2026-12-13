//! M6.318: a video's field type (Encore's フィールドタイプ) as DiscCraft reads it from the file's headers is what
//! ffprobe (a black box here) says of the same file: progressive, upper or lower field first, for MPEG-2 and H.264.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_test_support::{TempDir, ffmpeg, ffprobe};
use disccraft_transcode::{FieldType, field_type, fields_were_misread, fields_were_swapped};
use std::path::Path;
use std::process::Command;

/// ffprobe's field_order of the first video stream of `file`, as a field type.
fn probed(ffprobe: &Path, file: &Path) -> Option<FieldType> {
    let output = Command::new(ffprobe)
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .args(["stream=field_order", "-of", "csv=p=0"])
        .arg(file)
        .output()
        .ok()?;
    match String::from_utf8_lossy(&output.stdout)
        .trim()
        .trim_end_matches(',')
    {
        "progressive" => Some(FieldType::Progressive),
        "tt" => Some(FieldType::UpperFirst),
        "bb" => Some(FieldType::LowerFirst),
        _ => first_frame(ffprobe, file),
    }
}

/// ffprobe's flags of the first video frame of `file` (interlaced, top field first), as a field type: for a
/// Matroska file, whose stream field_order ffprobe gives as the stored and shown orders ("bt") (M6.645).
fn first_frame(ffprobe: &Path, file: &Path) -> Option<FieldType> {
    let output = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-read_intervals",
            "%+#1",
        ])
        .args([
            "-show_entries",
            "frame=interlaced_frame,top_field_first",
            "-of",
            "csv=p=0",
        ])
        .arg(file)
        .output()
        .ok()?;
    match String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()?
        .trim()
        .trim_end_matches(',')
    {
        "0,0" | "0,1" => Some(FieldType::Progressive),
        "1,1" => Some(FieldType::UpperFirst),
        "1,0" => Some(FieldType::LowerFirst),
        _ => None,
    }
}

#[test]
fn field_types_are_what_ffprobe_says() {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        eprintln!("ffmpeg / ffprobe not found; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("disccraft-field-type-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cases: [(&str, &[&str], FieldType); 7] = [
        (
            "upper.m2v",
            &[
                "-c:v",
                "mpeg2video",
                "-flags",
                "+ildct+ilme",
                "-vf",
                "setfield=tff",
                "-f",
                "mpeg2video",
            ],
            FieldType::UpperFirst,
        ),
        (
            "lower.m2v",
            &[
                "-c:v",
                "mpeg2video",
                "-flags",
                "+ildct+ilme",
                "-vf",
                "setfield=bff",
                "-f",
                "mpeg2video",
            ],
            FieldType::LowerFirst,
        ),
        (
            "lower.mpg",
            &[
                "-c:v",
                "mpeg2video",
                "-flags",
                "+ildct+ilme",
                "-vf",
                "setfield=bff",
                "-f",
                "vob",
            ],
            FieldType::LowerFirst,
        ),
        (
            "frames.mp4",
            &[
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ],
            FieldType::Progressive,
        ),
        (
            "fields.mp4",
            &[
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-flags",
                "+ildct+ilme",
                "-x264-params",
                "tff=1",
            ],
            FieldType::UpperFirst,
        ),
        // M6.645: the bottom field first in an MP4 and in a Matroska file (the order is in the pictures, not in the
        // `avcC` record); it had been taken for the top one.
        (
            "lower.mp4",
            &[
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-vf",
                "setfield=bff",
                "-flags",
                "+ildct+ilme",
                "-x264-params",
                "bff=1",
            ],
            FieldType::LowerFirst,
        ),
        (
            "lower.mkv",
            &[
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-vf",
                "setfield=bff",
                "-flags",
                "+ildct+ilme",
                "-x264-params",
                "bff=1",
            ],
            FieldType::LowerFirst,
        ),
    ];
    let mut checked = 0;
    for (name, args, expected) in cases {
        let file = dir.join(name);
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc2=size=720x480:rate=30000/1001")
            .args(["-t", "1"])
            .args(args)
            .arg(&file)
            .status();
        if !made.is_ok_and(|status| status.success()) {
            // The MPEG-2 encoder is ffmpeg's own; only H.264 needs libx264, which a build may lack.
            assert!(
                name.ends_with(".mp4") || name.ends_with(".mkv"),
                "ffmpeg cannot make {name}"
            );
            eprintln!("ffmpeg cannot make {name} (no libx264?); skipped");
            continue;
        }
        let oracle = probed(&ffprobe, &file);
        assert_eq!(oracle, Some(expected), "ffprobe on {name}");
        assert_eq!(field_type(&file), Some(expected), "{name}");
        checked += 1;
    }
    // A file that is no video at all has none.
    let text = dir.join("notes.txt");
    std::fs::write(&text, b"no pictures here").unwrap();
    assert_eq!(field_type(&text), None);
    assert_eq!(field_type(&dir.join("missing.m2v")), None);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(checked >= 2, "only {checked} cases could be made");
}

/// M6.569: DV's field order is its first frame's (the VAUX source control pack's FS flag), in a raw DV file and in
/// MOV and AVI: ffmpeg writes FS = 0 for upper field first and FS = 1 for lower; ffprobe (a black box) reads it back
/// the same way frame by frame.
#[test]
fn dv_field_order_is_its_first_frames() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("disccraft-dv-field-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (size, rate, pixels) in [
        ("720x480", "30000/1001", "yuv411p"),
        ("720x576", "25", "yuv420p"),
    ] {
        for (order, expected) in [
            ("tff", FieldType::UpperFirst),
            ("bff", FieldType::LowerFirst),
        ] {
            for (extension, format) in [("dv", "dv"), ("mov", "mov"), ("avi", "avi")] {
                let file = dir.join(format!("{order}-{pixels}.{extension}"));
                let made = Command::new(&ffmpeg)
                    .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                    .arg(format!("testsrc2=size={size}:rate={rate}"))
                    .args(["-vf", &format!("setfield={order}"), "-t", "0.2"])
                    .args(["-c:v", "dvvideo", "-pix_fmt", pixels, "-f", format])
                    .arg(&file)
                    .status()
                    .unwrap()
                    .success();
                assert!(made, "ffmpeg could not make {}", file.display());
                assert_eq!(field_type(&file), Some(expected), "{}", file.display());
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two 1920 x 1080 (or `size`) frames, 29.97 a second, each of two fields that come `order` (`tff`, `bff`, or `prog`:
/// whole frames), in `file`, coded with `args`.
fn make(ffmpeg: &Path, file: &Path, size: &str, order: &str, args: &[&str]) {
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={size}:rate=30000/1001"))
        .args(["-vf", &format!("setfield={order}"), "-frames:v", "2"])
        .args(args)
        .args(
            (order != "prog")
                .then_some(["-flags", "+ildct"])
                .into_iter()
                .flatten(),
        )
        .arg(file)
        .status()
        .unwrap();
    assert!(made.success(), "ffmpeg cannot make {}", file.display());
}

/// M6.794: ProRes says which field is first in its frames; FFV1 in its own, uncompressed video, UT Video, HuffYUV and
/// DNxHD in their containers. All had been taken for progressive video. (ffprobe says it of ProRes' frames too.)
#[test]
fn fields_are_read_from_prores_frames_and_from_containers() {
    let (Some(ffmpeg), Some(ffprobe)) = (ffmpeg(), ffprobe()) else {
        eprintln!("ffmpeg / ffprobe not found; skipping");
        return;
    };
    let dir = TempDir::new("container-field-type").unwrap();
    let prores = ["-c:v", "prores_ks", "-pix_fmt", "yuv422p10le"];
    let dnxhd = ["-c:v", "dnxhd", "-b:v", "145M", "-pix_fmt", "yuv422p"];
    let ffv1 = ["-c:v", "ffv1", "-level", "3", "-pix_fmt", "yuv422p"];
    let (ut, huff) = (
        ["-c:v", "utvideo", "-pix_fmt", "yuv422p"],
        ["-c:v", "huffyuv", "-pix_fmt", "yuv422p"],
    );
    let uncompressed = ["-c:v", "rawvideo", "-pix_fmt", "uyvy422"];
    let v210 = ["-c:v", "v210"];
    let cases: [(&str, &[&str], &[&str], &str); 8] = [
        ("prores", &prores, &["mov", "mkv", "mxf"], "1920x1080"),
        ("prores-sd", &prores, &["mov"], "720x486"),
        ("dnxhd", &dnxhd, &["mkv", "mxf"], "1920x1080"),
        ("ffv1", &ffv1, &["mov", "mkv", "avi"], "720x576"),
        ("ut", &ut, &["mov", "mkv", "avi"], "1920x1080"),
        ("huff", &huff, &["mov", "mkv", "avi"], "720x480"),
        ("uncompressed", &uncompressed, &["mov"], "1920x1080"),
        ("v210", &v210, &["mov"], "1920x1080"),
    ];
    for (name, args, extensions, size) in cases {
        for extension in extensions {
            for (order, expected) in [
                ("tff", FieldType::UpperFirst),
                ("bff", FieldType::LowerFirst),
                ("prog", FieldType::Progressive),
            ] {
                // ffmpeg's MXF does not say that DNxHD's bottom field is first.
                if (name, *extension, order) == ("dnxhd", "mxf", "bff") {
                    continue;
                }
                let file = dir.join(format!("{name}-{order}.{extension}"));
                make(&ffmpeg, &file, size, order, args);
                if name.starts_with("prores") {
                    let oracle = first_frame(&ffprobe, &file);
                    assert_eq!(oracle, Some(expected), "ffprobe on {}", file.display());
                }
                assert_eq!(field_type(&file), Some(expected), "{}", file.display());
                assert_eq!(
                    fields_were_misread(&file),
                    expected != FieldType::Progressive,
                    "{}",
                    file.display()
                );
                let _ = std::fs::remove_file(&file);
            }
        }
    }
    // 720p is never interlaced, whatever a file says.
    let file = dir.join("720p.mov");
    make(&ffmpeg, &file, "1280x720", "tff", &prores);
    assert_eq!(field_type(&file), None);
}

/// The bytes of the file `movie` with the two bytes of its `fiel` changed to `fiel`; when it has none, its bit rates
/// (`btrt`, 20 bytes) are made one, and a `free` box.
fn with_fiel(movie: &Path, fiel: [u8; 2]) -> Vec<u8> {
    let mut bytes = std::fs::read(movie).unwrap();
    let find = |kind: &[u8; 4]| bytes.array_windows::<4>().position(|found| found == kind);
    if let Some(at) = find(b"fiel") {
        bytes[at + 4..at + 6].copy_from_slice(&fiel);
    } else {
        let at = find(b"btrt").expect("no btrt");
        assert_eq!(bytes[at - 4..at], [0, 0, 0, 20]);
        let boxes = [0, 0, 0, 10, b'f', b'i', b'e', b'l', fiel[0], fiel[1]];
        bytes[at - 4..at + 6].copy_from_slice(&boxes);
        bytes[at + 6..at + 16].copy_from_slice(b"\0\0\0\x0Afree\0\0");
    }
    bytes
}

/// M6.794: what the coded video says of itself is believed before its container: a `fiel` that calls progressive
/// ProRes or H.264 interlaced changes nothing, and one that calls interlaced ProRes progressive does not either. An
/// H.264 movie whose `moov` is larger than the part of the file's end that is read is known by its sample description.
#[test]
fn a_wrong_container_changes_nothing_and_a_long_movie_is_read() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("wrong-container").unwrap();
    let prores = ["-c:v", "prores_ks", "-pix_fmt", "yuv422p10le"];
    let wrong = dir.join("wrong.mov");
    for (order, fiel, expected) in [
        ("prog", [2, 9], FieldType::Progressive),
        ("bff", [1, 0], FieldType::LowerFirst),
    ] {
        let file = dir.join(format!("{order}.mov"));
        make(&ffmpeg, &file, "1920x1080", order, &prores);
        std::fs::write(&wrong, with_fiel(&file, fiel)).unwrap();
        assert_eq!(field_type(&wrong), Some(expected), "{order}");
    }
    let h264 = |order: &str, parameters: &str| {
        let file = dir.join(format!("h264-{order}.mp4"));
        let made = Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc2=size=1920x1080:rate=30000/1001")
            .args(["-vf", &format!("setfield={order}"), "-frames:v", "2"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt"])
            .args(["yuv420p", "-x264-params", parameters])
            .arg(&file)
            .status();
        made.is_ok_and(|status| status.success()).then_some(file)
    };
    let (Some(frames), Some(fields)) = (h264("prog", "interlaced=0"), h264("bff", "bff=1")) else {
        eprintln!("ffmpeg has no libx264; skipping H.264");
        return;
    };
    // The same movies, as a long one is: their `moov`, the last box of the file, after 5 MB more, with 5 MB more at its
    // own end.
    let long = |movie: &[u8]| {
        let at = movie
            .array_windows::<4>()
            .position(|kind| kind == b"moov")
            .unwrap()
            - 4;
        let more = 5u32 << 20;
        let mut free = more.to_be_bytes().to_vec();
        free.extend(b"free");
        free.resize(more as usize, 0);
        let size = u32::from_be_bytes(movie[at..at + 4].try_into().unwrap());
        assert_eq!(at + size as usize, movie.len());
        [
            &movie[..at],
            &free,
            &(size + more).to_be_bytes(),
            &movie[at + 4..],
            &free,
        ]
        .concat()
    };
    for (movie, expected, by_container) in [
        (with_fiel(&frames, [2, 9]), FieldType::Progressive, false),
        (std::fs::read(&fields).unwrap(), FieldType::LowerFirst, true),
    ] {
        std::fs::write(&wrong, &movie).unwrap();
        assert_eq!(field_type(&wrong), Some(expected));
        assert!(!fields_were_misread(&wrong));
        std::fs::write(&wrong, long(&movie)).unwrap();
        assert_eq!(field_type(&wrong), Some(expected), "a long movie");
        assert_eq!(fields_were_misread(&wrong), by_container);
    }
}

/// M6.794: the compressed pictures of another coding can hold an interlaced MPEG-2 stream's headers (a sequence header
/// and its extension, a GOP, a picture and its coding extension) by chance, or hold them as pixels: whole frames in a
/// MOV, a Matroska file or an AVI had been taken for interlaced video because of them, and converted so.
#[test]
fn a_frame_that_holds_mpeg2_headers_is_not_interlaced() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("frames-with-headers").unwrap();
    // 1920 x 1080, 29.97 a second, not a progressive sequence; a frame picture, the top field first.
    let headers = [
        [
            0, 0, 1, 0xB3, 0x78, 0x04, 0x38, 0x34, 0xFF, 0xFF, 0xE0, 0x18,
        ]
        .as_slice(),
        &[0, 0, 1, 0xB5, 0x14, 0x42, 0x00, 0x01, 0x00, 0x00],
        &[0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x40],
        &[0, 0, 1, 0x00, 0x00, 0x0F, 0xFF, 0xF8],
        &[0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF3, 0x80, 0x00],
        &[0, 0, 1, 0x01],
    ]
    .concat();
    let stream = dir.join("headers.m2v");
    std::fs::write(&stream, &headers).unwrap();
    assert_eq!(field_type(&stream), Some(FieldType::UpperFirst));
    // Uncompressed frames with them as pixels, and FFV1 and HuffYUV whose second frame's middle is written over.
    let mut pixels = vec![0x80u8; 2 * 1920 * 1080 * 2];
    pixels[5000..5000 + headers.len()].copy_from_slice(&headers);
    let raw = dir.join("frames.yuv");
    std::fs::write(&raw, &pixels).unwrap();
    for extension in ["mov", "mkv", "avi"] {
        for coding in ["rawvideo", "ffv1", "huffyuv"] {
            let file = dir.join(format!("{coding}.{extension}"));
            if coding == "rawvideo" {
                let made = Command::new(&ffmpeg)
                    .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "uyvy422"])
                    .args(["-video_size", "1920x1080", "-framerate", "30000/1001", "-i"])
                    .arg(&raw)
                    .args(["-c:v", "copy"])
                    .arg(&file)
                    .status()
                    .unwrap();
                assert!(made.success(), "ffmpeg cannot make {}", file.display());
            } else {
                let args = ["-c:v", coding, "-pix_fmt", "yuv422p"];
                make(&ffmpeg, &file, "1920x1080", "prog", &args);
                let mut bytes = std::fs::read(&file).unwrap();
                let at = bytes.len() / 4 * 3;
                bytes[at..at + headers.len()].copy_from_slice(&headers);
                std::fs::write(&file, &bytes).unwrap();
            }
            let found = field_type(&file);
            assert!(
                matches!(found, None | Some(FieldType::Progressive)),
                "{}: {found:?}",
                file.display()
            );
            // It had been taken for interlaced video, and is converted again.
            assert!(fields_were_misread(&file), "{}", file.display());
            let _ = std::fs::remove_file(&file);
        }
    }
}

/// Which field ffmpeg's `idet` (a black box) finds first in the moving pictures of `file`.
fn detected(ffmpeg: &Path, file: &Path) -> Option<FieldType> {
    let output = Command::new(ffmpeg)
        .args(["-hide_banner", "-i"])
        .arg(file)
        .args(["-map", "0:v:0", "-vf", "idet", "-f", "null", "-"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stderr);
    let line = text
        .lines()
        .rfind(|line| line.contains("Multi frame detection:"))?;
    let count = |name: &str| -> Option<u32> {
        let after = line.split(name).nth(1)?;
        after.split_whitespace().next()?.parse().ok()
    };
    let (top, bottom) = (count("TFF:")?, count("BFF:")?);
    (top.max(bottom) > 3 && top.min(bottom) == 0).then_some(if top > bottom {
        FieldType::UpperFirst
    } else {
        FieldType::LowerFirst
    })
}

/// M6.799: an H.264 stream whose two headers about its field order contradict each other (ffmpeg's libx264 writes the
/// order it is told, the top field first by default, as the `pic_struct`, and the flags of the source's frames as the
/// order counts) has the order its pictures have: both of the ways to the same headers come out right, in every
/// container. Where nothing moves, or the pictures are whole frames, the hint stands as before.
#[test]
fn headers_in_dispute_are_settled_by_the_pictures() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("ffmpeg not found; skipping");
        return;
    };
    let dir = TempDir::new("disputed-fields").unwrap();
    let (top, bottom) = ("tinterlace=interleave_top", "tinterlace=interleave_bottom");
    let (upper, lower) = (FieldType::UpperFirst, FieldType::LowerFirst);
    // What is in the pictures, the flags of the frames, what libx264 is told, and whether the hint was wrong.
    let cases = [
        // NTSC DV, say, encoded without saying that its bottom field is first.
        ("flagged", bottom, "setfield=bff", "", lower, true),
        // Video without flags (the weaving's are taken off), and what it is is said.
        (
            "told",
            top,
            "setfield=bff,setfield=prog",
            "tff=1",
            upper,
            false,
        ),
        // The wrong order said.
        ("wrong", top, "setfield=tff", "bff=1", upper, true),
        // No dispute.
        ("agreed", bottom, "setfield=bff", "bff=1", lower, false),
        // Whole frames.
        ("frames", "framestep=2", "setfield=bff", "", upper, false),
    ];
    for (name, weave, flags, told, expected, swapped) in cases {
        for extension in ["mp4", "mov", "mkv", "ts"] {
            let file = dir.join(format!("{name}.{extension}"));
            let mut command = Command::new(&ffmpeg);
            let _ = command
                .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                .arg("testsrc2=size=720x480:rate=60000/1001")
                .args(["-vf", &format!("{weave},{flags}"), "-frames:v", "20"])
                .args(["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt"])
                .args(["yuv420p", "-flags", "+ildct+ilme"]);
            if !told.is_empty() {
                let _ = command.args(["-x264-params", told]);
            }
            if !command
                .arg(&file)
                .status()
                .is_ok_and(|status| status.success())
            {
                eprintln!("ffmpeg cannot make {name}.{extension} (no libx264?); skipped");
                return;
            }
            if name != "frames" {
                let oracle = detected(&ffmpeg, &file);
                assert_eq!(oracle, Some(expected), "idet on {name}.{extension}");
            }
            assert_eq!(field_type(&file), Some(expected), "{name}.{extension}");
            assert_eq!(fields_were_swapped(&file), swapped, "{name}.{extension}");
            assert!(!fields_were_misread(&file), "{name}.{extension}");
        }
    }
}
