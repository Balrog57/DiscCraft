//! M6.1013: the pictures and the sound of a program stream are taken out of it without reading a megabyte for each.

use std::cell::Cell;
use std::error::Error;

use craft_media::mpegts;
use craft_media::source::ByteSource;
use disccraft_mpeg2venc::encoder::{Encoder, EncoderConfig, Format};
use disccraft_psmux::mux::{AudioSource, MuxInput, mux_vobs};
use disccraft_transcode::{NearUnits, read_unit};

/// A file that counts the bytes read from it.
struct Counted {
    bytes: Vec<u8>,
    read: Cell<usize>,
}

impl ByteSource for Counted {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.read.set(self.read.get() + buf.len());
        self.bytes.read_at(offset, buf)
    }
}

/// `frames` NTSC pictures of noise, with a GOP every 15.
fn video(frames: usize) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut encoder = Encoder::new(EncoderConfig {
        standard: disccraft_mpeg2venc::Standard::Ntsc,
        gop_size: 15,
        bitrate: 6_000_000,
        max_bitrate: 8_000_000,
        wide: false,
        format: Format::Sd,
        pulldown: false,
    })?;
    let mut stream = Vec::new();
    let mut noise = 1_u32;
    for _ in 0..frames {
        let y = (0..720 * 480).map(|_| {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            100 + noise.to_be_bytes()[0] % 48
        });
        stream.extend(encoder.encode_frame(&disccraft_mpeg2venc::Frame420 {
            width: 720,
            height: 480,
            y: y.collect(),
            cb: vec![128; 360 * 240],
            cr: vec![128; 360 * 240],
        })?);
    }
    stream.extend(encoder.finish());
    Ok(stream)
}

/// A title of 60 pictures with stereo AC-3, as a program stream.
fn title() -> Result<Vec<u8>, Box<dyn Error>> {
    let pictures = video(60)?;
    let parsed = disccraft_psmux::es::parse_video(&pictures, 27_000_000)?;
    let sound = disccraft_ac3enc::silent_frame(2, false, 192)?.repeat(64);
    let frames = disccraft_psmux::es::parse_ac3(&sound, 27_000_000)?;
    let mut sink = disccraft_psmux::sink::MemorySink::default();
    let _ = mux_vobs(
        &MuxInput {
            video: &parsed,
            video_data: &pictures,
            audio: vec![AudioSource::Ac3 {
                stream: &frames,
                data: &sound,
            }],
            audio_start_pts: 27_000_000,
            subpictures: Vec::new(),
            cell_starts: vec![0],
            vob_id: 1,
            ntsc: true,
        },
        &mut sink,
    )?;
    Ok(sink.sectors.concat())
}

#[test]
fn units_are_read_from_about_where_they_are() -> Result<(), Box<dyn Error>> {
    let source = Counted {
        bytes: title()?,
        read: Cell::new(0),
    };
    let file = mpegts::open(&source)?;
    assert_eq!(file.streams.len(), 2);
    for (number, stream) in file.streams.iter().enumerate() {
        let count = stream.units.len();
        assert!(count >= 60, "{count} units");
        source.read.set(0);
        let whole: Vec<Vec<u8>> = (0..count)
            .map(|unit| file.read_unit(&source, number, unit))
            .collect::<Result<_, _>>()?;
        let before = source.read.replace(0);
        let mut near = NearUnits::new(&source, &file, number);
        let units: Vec<Vec<u8>> = (0..count)
            .map(|unit| near.read(unit))
            .collect::<Result<_, _>>()?;
        assert!(
            units == whole,
            "the units of stream {number} are not the same"
        );
        let read = source.read.get();
        assert!(
            read * 2 < before,
            "{read} bytes of stream {number}, not less than half of {before}"
        );

        // Not one after another, and one of them alone.
        for unit in (0..count).step_by(7).chain([1, 0, count - 1]) {
            assert!(near.read(unit)? == whole[unit], "unit {unit} of {number}");
        }
        assert!(near.read(count).is_err());
        source.read.set(0);
        assert!(read_unit(&source, &file, number, 20)? == whole[20]);
        let read = source.read.get();
        let least = file.streams[number].units[20].size as usize * 3 + 128 * 1024;
        assert!(read <= least, "{read} bytes for a unit, more than {least}");
    }
    Ok(())
}
