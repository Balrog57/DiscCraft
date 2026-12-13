//! A small `VIDEO_TS` folder that is whole, without a disc build (M6.900).

/// The files of a `VIDEO_TS` folder of one title set, name and bytes: IFOs of two sectors with the addresses of the
/// files alone, the bytes of their copies, and 35 sectors of video that nothing plays.
#[must_use]
pub fn dvd_files() -> Vec<(&'static str, Vec<u8>)> {
    let ifo = |magic: &[u8], addresses: &[(usize, u8)]| {
        let mut data = magic.to_vec();
        data.resize(4096, 0);
        for (at, value) in addresses {
            if let Some(byte) = data.get_mut(*at) {
                *byte = *value;
            }
        }
        data
    };
    // The last sector of the manager and of its IFO, one title set, the title table in sector 1: a title, where its set
    // is.
    let manager = [
        (0x0F, 3),
        (0x1F, 1),
        (0x3F, 1),
        (0xC7, 1),
        (2049, 1),
        (2055, 19),
        (2062, 1),
        (2063, 1),
        (2067, 4),
    ];
    // The last sector of the set and of its IFO, the video's start, the cell table in sector 1: one cell of 35 sectors.
    let titles = [
        (0x0F, 38),
        (0x1F, 1),
        (0xC7, 2),
        (0xE3, 1),
        (2049, 1),
        (2055, 19),
        (2067, 34),
    ];
    let manager = ifo(b"DVDVIDEO-VMG", &manager);
    let titles = ifo(b"DVDVIDEO-VTS", &titles);
    // `as` is inside `u8`.
    let video = (0..35 * 2048).map(|at| (at % 251) as u8).collect();
    vec![
        ("VIDEO_TS.IFO", manager.clone()),
        ("VIDEO_TS.BUP", manager),
        ("VTS_01_0.IFO", titles.clone()),
        ("VTS_01_1.VOB", video),
        ("VTS_01_0.BUP", titles),
    ]
}
