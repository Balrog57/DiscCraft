//! Experimental overlay for an already timed DiscCraft AVC/LPCM motion menu.
//! See menu_join.md for input requirements and the hardware test.

use disccraft_bdmv::StreamCoding;
use disccraft_bdmv::mpls::{ConnectionCondition, PlayList, Playback, read_mpls, write_mpls};
use std::error::Error;
use std::fs;
use std::path::Path;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn number(name: &str) -> Result<[u8; 5]> {
    if name.len() != 5 || !name.bytes().all(|b| b.is_ascii_digit()) {
        return Err("expected a five-digit identifier".into());
    }
    Ok(name.as_bytes().try_into()?)
}

// Leave every packet address and arrival timestamp intact. Replaying the
// initial IG epoch at each boundary can reset the active composition.
fn continuation(data: &mut [u8], ig: u16, duration: u32) -> Result<usize> {
    let (packets, tail) = data.as_chunks_mut::<192>();
    if !tail.is_empty() || !(0x20..0x1fff).contains(&ig) {
        return Err("invalid M2TS length or graphics PID".into());
    }
    let mut previous = None;
    let mut elapsed = 0u64;
    let mut replaced = 0;
    for packet in packets {
        if packet[4] != 0x47 {
            return Err("missing TS sync byte".into());
        }
        let ats = u32::from_be_bytes(packet[..4].try_into()?) & 0x3fff_ffff;
        if let Some(last) = previous {
            elapsed += u64::from(ats.wrapping_sub(last) & 0x3fff_ffff);
        }
        previous = Some(ats);
        if u16::from_be_bytes([packet[5], packet[6]]) & 0x1fff == ig {
            packet[5..8].copy_from_slice(&[0x1f, 0xff, 0x10]);
            packet[8..].fill(0xff);
            replaced += 1;
        }
    }
    if replaced == 0 || elapsed >= u64::from(duration) * 600 {
        return Err("missing IG packets or arrival span exceeds the play window".into());
    }
    Ok(replaced)
}

fn repeat(list: &mut PlayList, clip: [u8; 5], count: usize) -> Result<(u16, u32)> {
    let [first] = list.items.as_slice() else {
        return Err("expected one play item".into());
    };
    let stn = &first.streams;
    if !(2..=999).contains(&count)
        || list.playback != Playback::Sequential
        || !list.sub_paths.is_empty()
        || first.connection != ConnectionCondition::NON_SEAMLESS
        || first.still_mode != 0
        || first.clip == clip
        || stn.ig_sub_path.is_some()
        || !stn.pg.is_empty()
        || stn.ig.len() != 1
        || stn.video.len() != 1
        || stn.audio.len() != 1
    {
        return Err("expected a motion menu, a distinct clip and 2..999 plays".into());
    }
    let ig = stn.ig[0].pid;
    let duration = first
        .out_time
        .checked_sub(first.in_time)
        .ok_or("reversed span")?;
    if !matches!(stn.video[0].coding, StreamCoding::H264Video { .. })
        || !matches!(
            stn.audio[0].coding,
            StreamCoding::Lpcm { sample_rate: 1, .. }
        )
        || !matches!(stn.ig[0].coding, StreamCoding::Igs { .. })
        || ig == stn.video[0].pid
        || ig == stn.audio[0].pid
        || duration == 0
        || !duration.is_multiple_of(225)
    {
        return Err("expected AVC, 48 kHz LPCM, inline IG and whole 5 ms audio units".into());
    }
    let mut next = first.clone();
    next.clip = clip;
    next.connection = ConnectionCondition::SEAMLESS;
    list.items.resize(count, next);
    Ok((ig, duration))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [source, playlist, extra, plays, output] = args.as_slice() else {
        return Err(
            "usage: menu_join <source> <playlist> <unused clip> <plays> <new overlay>".into(),
        );
    };
    number(playlist)?;
    let root = Path::new(source).join("BDMV");
    let path = format!("PLAYLIST/{playlist}.mpls");
    let original = fs::read(root.join(&path))?;
    let mut list = read_mpls(&original)?;
    if write_mpls(&list)? != original {
        return Err("unsupported playlist fields".into());
    }
    let (ig, duration) = repeat(&mut list, number(extra)?, plays.parse()?)?;
    let name = std::str::from_utf8(&list.items[0].clip)?;
    number(name)?;
    let stream = format!("STREAM/{extra}.m2ts");
    let info = format!("CLIPINF/{extra}.clpi");
    for file in [&stream, &info, &format!("BACKUP/{info}")] {
        if root.join(file).try_exists()? {
            return Err("clip number already in use".into());
        }
    }
    let mut data = fs::read(root.join(format!("STREAM/{name}.m2ts")))?;
    let replaced = continuation(&mut data, ig, duration)?;
    let clpi = fs::read(root.join(format!("CLIPINF/{name}.clpi")))?;
    let bytes = write_mpls(&list)?;
    fs::create_dir(output)?;
    let dest = Path::new(output).join("BDMV");
    fs::create_dir_all(dest.join("STREAM"))?;
    fs::write(dest.join(stream), data)?;
    for dir in [&dest, &dest.join("BACKUP")] {
        fs::create_dir_all(dir.join("PLAYLIST"))?;
        fs::create_dir_all(dir.join("CLIPINF"))?;
        fs::write(dir.join(&path), &bytes)?;
        fs::write(dir.join(&info), &clpi)?;
    }
    println!("{plays} items, {replaced} IG packets replaced in the continuation");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{continuation, repeat};
    use disccraft_bdmv::mpls::{ConnectionCondition, PlayItem, PlayList, StnTable};
    use disccraft_bdmv::{Stream, StreamCoding};

    #[test]
    fn only_later_items_use_the_continuation() {
        let first = PlayItem {
            clip: *b"00007",
            out_time: 45000,
            streams: StnTable {
                video: vec![Stream {
                    pid: 0x1011,
                    coding: StreamCoding::H264Video {
                        video_format: 6,
                        frame_rate: 2,
                        aspect: 3,
                    },
                }],
                audio: vec![Stream {
                    pid: 0x1100,
                    coding: StreamCoding::Lpcm {
                        audio_format: 3,
                        sample_rate: 1,
                        language: *b"und",
                    },
                }],
                ig: vec![Stream {
                    pid: 0x1401,
                    coding: StreamCoding::Igs { language: *b"und" },
                }],
                ..StnTable::default()
            },
            ..PlayItem::default()
        };
        let mut list = PlayList {
            items: vec![first.clone()],
            ..PlayList::default()
        };
        let extra = *b"00008";
        assert!(repeat(&mut list, first.clip, 3).is_err());
        assert!(repeat(&mut list, extra, 1000).is_err());
        list.items[0].out_time -= 1;
        assert!(repeat(&mut list, extra, 3).is_err());
        list.items[0].out_time += 1;
        assert_eq!(repeat(&mut list, extra, 3).unwrap(), (0x1401, 45000));
        assert_eq!(list.items.len(), 3);
        assert_eq!(list.items[0], first);
        assert_eq!(list.items[1].clip, extra);
        assert_eq!(list.items[1].connection, ConnectionCondition::SEAMLESS);
        assert_eq!(list.items[1], list.items[2]);
    }

    #[test]
    fn null_only_ig_and_check_wrapped_arrival_span() {
        let mut data = [0u8; 384];
        data[..8].copy_from_slice(&[0x3f, 0xff, 0xff, 0xff, 0x47, 0x54, 0, 0x10]);
        data[192..200].copy_from_slice(&[0, 0, 2, 87, 0x47, 0x10, 0x11, 0x10]);
        let original = data;
        assert!(continuation(&mut data.clone(), 0x1400, 1).is_err());
        assert!(continuation(&mut data.clone(), 0x1401, 2).is_err());
        assert!(continuation(&mut data[..383], 0x1400, 2).is_err());
        assert_eq!(continuation(&mut data, 0x1400, 2).unwrap(), 1);
        assert_eq!(data[..5], original[..5]);
        assert_eq!(data[5..8], [0x1f, 0xff, 0x10]);
        assert_eq!(data[8..192], [0xff; 184]);
        assert_eq!(data[192..], original[192..]);
    }
}
