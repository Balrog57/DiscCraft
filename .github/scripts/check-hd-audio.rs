use std::io::{BufReader, BufWriter, Error, ErrorKind, Write};
use std::fs::File;
use disccraft_m2tsmux::{EsInput, MuxConfig, StreamKind, hd_audio_units, mux_m2ts};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let input = args.next().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "missing source clip"))?;
    let output = args.next().ok_or_else(|| Error::new(ErrorKind::InvalidInput, "missing output clip"))?;
    let mut streams = Vec::new();
    for (pid, kind) in [(0x1100, StreamKind::TrueHd), (0x1101, StreamKind::DtsHdMa)] {
        let units = hd_audio_units(BufReader::new(File::open(&input)?), pid, kind)?;
        streams.push(EsInput { pid, kind, units });
    }
    let mut writer = BufWriter::new(File::options().write(true).create_new(true).open(&output)?);
    let layout = mux_m2ts(&streams, &MuxConfig::default(), &mut writer)?;
    writer.flush()?;
    drop(writer);
    for stream in streams {
        let units = hd_audio_units(BufReader::new(File::open(&output)?), stream.pid, stream.kind)?;
        if units != stream.units {
            return Err(Error::new(ErrorKind::InvalidData, "encoded access units changed during remux").into());
        }
        println!("PID {:#06x} {:?}: {} PES payloads and timestamps match", stream.pid, stream.kind, units.len());
    }
    println!("{layout:?}");
    Ok(())
}
