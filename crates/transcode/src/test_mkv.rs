//! Small Matroska files built in memory for the tests of the readers that take untrusted Matroska bytes
//! ([`crate::mkv_probe`], [`crate::own_source`]), and the corruptions the hostile-input tests feed them (M6.672).
//!
//! Written from RFC 9559 (EBML element IDs, sizes as variable-length integers, the Segment's Info, Tracks, Cues and
//! Clusters, SimpleBlocks of a track number and a 16-bit time relative to the Cluster's Timestamp).

#![allow(clippy::indexing_slicing)]

/// An element: its ID (as written, 1 to 4 bytes) and an 8-byte size, so a corrupted size byte gives a large one.
pub(crate) fn el(id: u32, body: &[u8]) -> Vec<u8> {
    let id_bytes = id.to_be_bytes();
    let skip = id_bytes.iter().take_while(|byte| **byte == 0).count();
    let mut out = id_bytes[skip..].to_vec();
    out.push(0x01);
    out.extend_from_slice(&(body.len() as u64).to_be_bytes()[1..]);
    out.extend_from_slice(body);
    out
}

/// An unsigned integer element's body, 8 bytes.
pub(crate) fn uint(value: u64) -> Vec<u8> {
    value.to_be_bytes().to_vec()
}

/// A SimpleBlock of track `track` at `time` (relative to its Cluster's), a keyframe, with `payload`.
pub(crate) fn simple_block(track: u8, time: i16, payload: &[u8]) -> Vec<u8> {
    let mut body = vec![0x80 | track];
    body.extend_from_slice(&time.to_be_bytes());
    body.push(0x80);
    body.extend_from_slice(payload);
    el(0xA3, &body)
}

/// What a test file holds.
pub(crate) struct Spec {
    /// The video frames' payloads, a block each.
    pub(crate) frames: Vec<Vec<u8>>,
    /// When the video frame of a number is shown, in milliseconds from the Cluster's Timestamp ([`every_40_ms`]).
    pub(crate) shown: fn(usize) -> i16,
    /// Sound blocks (track 2) every 40 ms to this many milliseconds.
    pub(crate) sound_ms: u16,
    /// The Cluster's Timestamp, in milliseconds.
    pub(crate) cluster_ms: u64,
    /// The segment's Duration, in milliseconds.
    pub(crate) duration_ms: f64,
    /// Bytes put in the Segment after the Cluster.
    pub(crate) tail: Vec<u8>,
}

/// The times of 25 frames a second ([`Spec::shown`]).
pub(crate) fn every_40_ms(index: usize) -> i16 {
    i16::try_from(index * 40).unwrap_or(i16::MAX)
}

/// A Matroska file: an EBML header; a Segment with Info (1 ms units), Tracks (video track 1 as Video for Windows
/// `MPNG`, 2 x 1 pixels, 25 frames a second, a Colour element; sound track 2 as 16-bit PCM), Cues naming the one
/// Cluster for track 1, and the Cluster with the video's blocks and the sound's.
pub(crate) fn file(spec: &Spec) -> Vec<u8> {
    let header = el(
        0x1A45_DFA3,
        &[
            el(0x4286, &uint(1)),
            el(0x42F7, &uint(1)),
            el(0x42F2, &uint(4)),
            el(0x42F3, &uint(8)),
            el(0x4282, b"matroska"),
            el(0x4287, &uint(4)),
            el(0x4285, &uint(2)),
        ]
        .concat(),
    );
    let info = el(
        0x1549_A966,
        &[
            el(0x2A_D7B1, &uint(1_000_000)),
            el(0x4489, &spec.duration_ms.to_be_bytes()),
            el(0x4D80, b"test"),
            el(0x5741, b"test"),
        ]
        .concat(),
    );
    let mut bitmap = 40u32.to_le_bytes().to_vec();
    bitmap.extend_from_slice(&2i32.to_le_bytes());
    bitmap.extend_from_slice(&1i32.to_le_bytes());
    bitmap.extend_from_slice(&[1, 0, 24, 0]);
    bitmap.extend_from_slice(b"MPNG");
    bitmap.resize(40, 0);
    let colour = el(
        0x55B0,
        &[
            el(0x55B1, &uint(1)),
            el(0x55B9, &uint(1)),
            el(0x55BA, &uint(1)),
            el(0x55BB, &uint(1)),
        ]
        .concat(),
    );
    let video = el(
        0xAE,
        &[
            el(0xD7, &uint(1)),
            el(0x73C5, &uint(1)),
            el(0x83, &uint(1)),
            el(0x9C, &uint(0)),
            el(0x86, b"V_MS/VFW/FOURCC"),
            el(0x63A2, &bitmap),
            el(0x23_E383, &uint(40_000_000)),
            el(
                0xE0,
                &[el(0xB0, &uint(2)), el(0xBA, &uint(1)), colour].concat(),
            ),
        ]
        .concat(),
    );
    let sound = el(
        0xAE,
        &[
            el(0xD7, &uint(2)),
            el(0x73C5, &uint(2)),
            el(0x83, &uint(2)),
            el(0x9C, &uint(0)),
            el(0x86, b"A_PCM/INT/LIT"),
            el(
                0xE1,
                &[
                    el(0xB5, &48_000f64.to_be_bytes()),
                    el(0x9F, &uint(1)),
                    el(0x6264, &uint(16)),
                ]
                .concat(),
            ),
        ]
        .concat(),
    );
    let tracks = el(0x1654_AE6B, &[video, sound].concat());
    let mut blocks = Vec::new();
    for (index, frame) in spec.frames.iter().enumerate() {
        blocks.extend_from_slice(&simple_block(1, (spec.shown)(index), frame));
    }
    let mut at = 0u16;
    while at < spec.sound_ms {
        let time = i16::try_from(at).unwrap_or(i16::MAX);
        blocks.extend_from_slice(&simple_block(2, time, &[0; 8]));
        at = at.saturating_add(40);
    }
    let cluster = el(
        0x1F43_B675,
        &[el(0xE7, &uint(spec.cluster_ms)), blocks].concat(),
    );
    // The Cues' size does not depend on the position they name (8-byte integers): place them, then the Cluster.
    let cues = |position: u64| {
        el(
            0x1C53_BB6B,
            &el(
                0xBB,
                &[
                    el(0xB3, &uint(spec.cluster_ms)),
                    el(
                        0xB7,
                        &[el(0xF7, &uint(1)), el(0xF1, &uint(position))].concat(),
                    ),
                ]
                .concat(),
            ),
        )
    };
    let before_cluster = (info.len() + tracks.len() + cues(0).len()) as u64;
    let segment = el(
        0x1853_8067,
        &[
            info,
            tracks,
            cues(before_cluster),
            cluster,
            spec.tail.clone(),
        ]
        .concat(),
    );
    [header, segment].concat()
}

/// A PNG of `width` x 1 pixels of RGB `rgb`.
pub(crate) fn png(rgb: &[u8]) -> Vec<u8> {
    let mut encoded = Vec::new();
    let width = u32::try_from(rgb.len() / 3).unwrap_or(1);
    {
        let mut encoder = png::Encoder::new(&mut encoded, width, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        if let Ok(mut writer) = encoder.write_header() {
            let _ = writer.write_image_data(rgb);
        }
    }
    encoded
}

/// The usual test file: five 2 x 1 PNG frames (200 ms of picture) from time 0 and sound running on to 480 ms, a
/// Duration of 480 ms.
pub(crate) fn usual() -> Vec<u8> {
    file(&Spec {
        frames: (0u8..5)
            .map(|frame| png(&[frame * 40, 0, 0, 0, frame * 40, 0]))
            .collect(),
        shown: every_40_ms,
        sound_ms: 480,
        cluster_ms: 0,
        duration_ms: 480.0,
        tail: Vec::new(),
    })
}

/// A small deterministic generator (xorshift64*) for the corruptions.
pub(crate) struct Noise(u64);

impl Noise {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub(crate) fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % (bound.max(1) as u64)).unwrap_or(0)
    }
}

/// The corruptions of `bytes` the hostile-input tests try: every truncation, each byte set to 0x00, 0x01 (the start
/// of an 8-byte size) and 0xFF (an unknown size, a huge one) and flipped, and `random` more of one to eight random
/// bytes changed (from `seed`).
pub(crate) fn corruptions(bytes: &[u8], random: usize, seed: u64) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for length in 0..bytes.len() {
        out.push(bytes[..length].to_vec());
    }
    for at in 0..bytes.len() {
        for value in [0x00, 0x01, 0xFF, bytes[at] ^ 0xFF] {
            if bytes[at] != value {
                let mut changed = bytes.to_vec();
                changed[at] = value;
                out.push(changed);
            }
        }
    }
    let mut noise = Noise::new(seed);
    for _ in 0..random {
        let mut changed = bytes.to_vec();
        for _ in 0..1 + noise.below(8) {
            let at = noise.below(changed.len());
            changed[at] = (noise.next() & 0xFF) as u8;
        }
        out.push(changed);
    }
    out
}
