//! M6.569: a frame's field scan comes from its VAUX source control pack (ITU-R BT.1618-1 Table 14): IL = 0 is
//! progressive, FS = 1 field 1 (the lower field) first, FS = 0 field 2 (the upper field) first; without the pack DV's
//! usual lower field first.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use disccraft_dv::{DIF_BLOCK, Hd, SEQUENCE, Scan, header};

/// The first DIF sequence of a 525/60 frame: its header, subcode and VAUX blocks, with the VAUX source control pack
/// (PC0 0x61) first in the first VAUX block when `control` gives its PC3.
fn sequence(control: Option<u8>) -> Vec<u8> {
    let mut frame = vec![0u8; SEQUENCE];
    frame[..3].copy_from_slice(&[0x1F, 0x07, 0x00]);
    frame[3] = 0x3F;
    frame[DIF_BLOCK] = 0x3F;
    frame[2 * DIF_BLOCK] = 0x3F;
    frame[3 * DIF_BLOCK] = 0x5F;
    if let Some(pc3) = control {
        let pack = 3 * DIF_BLOCK + 3;
        frame[pack..pack + 5].copy_from_slice(&[0x61, 0x3F, 0xC8, pc3, 0xFF]);
    }
    frame
}

#[test]
fn the_source_control_pack_says_how_the_fields_are_scanned() {
    // FF FS FC IL in the top four bits of PC3, the reserved bits set as the format asks.
    for (pc3, scan) in [
        (0b1111_1100, Scan::LowerFieldFirst),
        (0b1011_1100, Scan::UpperFieldFirst),
        (0b1110_1100, Scan::Progressive),
        (0b1010_1100, Scan::Progressive),
        // A field shown twice (FF = 0) still says which.
        (0b0111_1100, Scan::LowerFieldFirst),
        (0b0011_1100, Scan::UpperFieldFirst),
    ] {
        assert_eq!(
            header(&sequence(Some(pc3))).unwrap().scan,
            scan,
            "PC3 {pc3:08b}"
        );
    }
    assert_eq!(header(&sequence(None)).unwrap().scan, Scan::LowerFieldFirst);
}

/// The first DIF sequence of a DVCPRO HD frame (M6.712): the VAUX source pack (PC0 0x60) with its PC3 `source`
/// (50/60 and STYPE), the source control pack with its PC3 `control`, and the FSP bit of the header block's ID
/// (`first_channels`: channel 0, else channel 2).
fn hd_sequence(source: u8, control: Option<u8>, first_channels: bool) -> Vec<u8> {
    let mut frame = sequence(None);
    frame[1] = if first_channels { 0x07 } else { 0x03 };
    if source & 0x20 != 0 {
        frame[3] = 0xBF;
    }
    let pack = 3 * DIF_BLOCK + 3;
    frame[pack..pack + 5].copy_from_slice(&[0x60, 0xFF, 0xFF, source, 0xFF]);
    if let Some(pc3) = control {
        frame[pack + 5..pack + 10].copy_from_slice(&[0x61, 0x3F, 0xCA, pc3, 0xFF]);
    }
    frame
}

/// M6.712: DVCPRO HD is told by the VAUX source pack's signal type (ST 370 Table 14): 1080 lines interlaced, field 1
/// (the upper) first unless FS = 0 (Table 16); 720 lines progressive, each picture half a DIF frame, the second when
/// its channels are 2 and 3 (FSP = 0), and a DIF frame showing one picture twice when FF = 0 (Table 17).
#[test]
fn dvcpro_hd_is_told_by_its_source_pack() {
    for (source, control, hd, scan, size, rate, bytes) in [
        (
            0b1101_0100,
            Some(0b1111_1100),
            Hd::Lines1080,
            Scan::UpperFieldFirst,
            (1_280, 1_080),
            (30_000, 1_001),
            480_000,
        ),
        (
            0b1101_0101,
            None,
            Hd::Lines1080,
            Scan::UpperFieldFirst,
            (1_280, 1_080),
            (30_000, 1_001),
            480_000,
        ),
        (
            0b1111_0100,
            Some(0b1011_1100),
            Hd::Lines1080,
            Scan::LowerFieldFirst,
            (1_440, 1_080),
            (25, 1),
            576_000,
        ),
        (
            0b1101_1000,
            Some(0b1111_1100),
            Hd::Lines720 {
                second: false,
                twice: None,
            },
            Scan::Progressive,
            (960, 720),
            (60_000, 1_001),
            240_000,
        ),
        (
            0b1111_1000,
            Some(0b0011_1100),
            Hd::Lines720 {
                second: false,
                twice: Some(true),
            },
            Scan::Progressive,
            (960, 720),
            (50, 1),
            288_000,
        ),
    ] {
        let header = header(&hd_sequence(source, control, true)).unwrap();
        assert_eq!(header.hd, Some(hd), "{source:08b}");
        assert_eq!(header.scan, scan, "{source:08b}");
        assert!(header.wide);
        assert_eq!((header.width(), header.height()), size);
        assert_eq!(header.frame_rate(), rate);
        assert_eq!(header.frame_bytes(), bytes);
    }
    // The second picture of a 720-line DIF frame, whose first is shown twice.
    let header = header(&hd_sequence(0b1101_1000, Some(0b0111_1100), false)).unwrap();
    assert_eq!(
        header.hd,
        Some(Hd::Lines720 {
            second: true,
            twice: Some(false)
        })
    );
}
