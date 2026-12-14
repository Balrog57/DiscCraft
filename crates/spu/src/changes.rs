//! M6.833: CHG_COLCON, the command of a subpicture unit that gives its four pixel values other colours and contrasts
//! in some lines, from some columns on.
//!
//! Its parameters are their size (two bytes, counted in), then for each group of lines four bytes `0s ss nt tt` (the
//! first line `sss`, the last one `ttt`, `n` changes) and `n` times six bytes (the first column, colours as in
//! SET_COLOR, contrasts as in SET_CONTR), then the end marker `0F FF FF FF`. Lines and columns count from the corner
//! of the frame, as SET_DAREA's do.

use std::ops::Range;

/// Lines of a subpicture in which the pixel values stand for other colours and contrasts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineChange {
    /// The first line, counted from the top of the frame (as [`crate::SpuParams::y`]).
    pub first: u16,
    /// The last line (changed too).
    pub last: u16,
    /// What changes along these lines, from left to right.
    pub columns: Vec<ColumnChange>,
}

/// What the pixel values stand for from a column on, up to the next change or the right edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnChange {
    /// The first column, counted from the left of the frame (as [`crate::SpuParams::x`]).
    pub column: u16,
    /// Palette index for pixel values 0..=3.
    pub colors: [u8; 4],
    /// Alpha value for pixel values 0..=3.
    pub alpha: [u8; 4],
}

/// What follows the last group of lines.
const END: [u8; 4] = [0x0F, 0xFF, 0xFF, 0xFF];

/// The most columns a group of lines can change at: its count has four bits.
pub(crate) const MOST_COLUMNS: usize = 15;

/// The groups of lines in the parameters `area` of a CHG_COLCON (their size first): the first and the last line, and
/// where the changes along them are in `area`. A damaged command gives those that are whole.
fn groups(area: &[u8]) -> Vec<(u16, u16, Range<usize>)> {
    let mut found = Vec::new();
    let mut at = 2usize;
    while let Some(&[a, b, c, d]) = area.get(at..).and_then(<[u8]>::first_chunk::<4>) {
        let columns = at + 4..at + 4 + usize::from(c >> 4) * 6;
        if [a, b, c, d] == END || columns.end > area.len() {
            break;
        }
        at = columns.end;
        let line = |high: u8, low: u8| u16::from_be_bytes([high & 0x0F, low]);
        found.push((line(a, b), line(c, d), columns));
    }
    found
}

/// The lines that the parameters `area` of a CHG_COLCON change.
pub(crate) fn line_changes(area: &[u8]) -> Vec<LineChange> {
    let column_change = |&[high, low, c0, c1, a0, a1]: &[u8; 6]| ColumnChange {
        column: u16::from_be_bytes([high & 0x0F, low]),
        colors: [c1 & 15, c1 >> 4, c0 & 15, c0 >> 4],
        alpha: [a1 & 15, a1 >> 4, a0 & 15, a0 >> 4],
    };
    groups(area)
        .into_iter()
        .filter_map(|(first, last, columns)| {
            let (columns, _) = area.get(columns)?.as_chunks::<6>();
            Some(LineChange {
                first,
                last,
                columns: columns.iter().map(column_change).collect(),
            })
        })
        .collect()
}

/// Where the parameters `area` of a CHG_COLCON command (from their two bytes of size on) name colours: each position
/// is that of two bytes, four palette indices as a SET_COLOR command has them.
#[must_use]
pub fn changed_color_positions(area: &[u8]) -> Vec<usize> {
    groups(area)
        .into_iter()
        .flat_map(|(_, _, columns)| columns.step_by(6).map(|at| at + 2))
        .collect()
}

/// The CHG_COLCON command of `changes` (nothing for none). `None` when they do not fit in one.
pub(crate) fn command(changes: &[LineChange]) -> Option<Vec<u8>> {
    if changes.is_empty() {
        return Some(Vec::new());
    }
    let mut area = vec![0, 0];
    for change in changes {
        if change.first > change.last || change.columns.len() > MOST_COLUMNS {
            return None;
        }
        let count = u8::try_from(change.columns.len()).ok()? << 4;
        let [first, last] = [change.first, change.last].map(u16::to_be_bytes);
        if first[0] > 3 || last[0] > 3 {
            return None;
        }
        area.extend([first[0], first[1], count | last[0], last[1]]);
        for column in &change.columns {
            let [high, low] = column.column.to_be_bytes();
            let all = column.colors.iter().chain(&column.alpha);
            if high > 3 || all.copied().any(|value| value > 15) {
                return None;
            }
            let [c0, c1, c2, c3] = column.colors;
            let [a0, a1, a2, a3] = column.alpha;
            area.extend([high, low]);
            area.extend([c3 << 4 | c2, c1 << 4 | c0, a3 << 4 | a2, a1 << 4 | a0]);
        }
    }
    area.extend(END);
    let size = u16::try_from(area.len()).ok()?.to_be_bytes();
    if let Some(head) = area.first_chunk_mut::<2>() {
        *head = size;
    }
    area.insert(0, 0x07);
    Some(area)
}

#[cfg(test)]
mod tests {
    use super::{changed_color_positions, command, line_changes};
    use crate::{Bitmap, ColumnChange, DecodedSpu, LineChange, SpuParams, decode_spu};

    /// The parameters of the worked example in US 6,871,008 (a display area from column 06Eh, line 0C8h to column
    /// 261h, line 12Bh): the whole area changes at its left edge and again at column 88h.
    const EXAMPLE: [u8; 22] = [
        0x00, 0x16, 0x00, 0xC8, 0x21, 0x2B, 0x00, 0x6E, 0xAF, 0x0A, 0x00, 0x00, 0x00, 0x88, 0xAF,
        0x0A, 0xFF, 0xF0, 0x0F, 0xFF, 0xFF, 0xFF,
    ];

    #[test]
    fn a_colour_change_is_read_and_written() {
        let changes = line_changes(&EXAMPLE);
        let column = |column, alpha| ColumnChange {
            column,
            colors: [10, 0, 15, 10],
            alpha,
        };
        assert_eq!(
            changes,
            [LineChange {
                first: 0xC8,
                last: 0x12B,
                columns: vec![column(0x6E, [0; 4]), column(0x88, [0, 15, 15, 15])],
            }]
        );
        assert_eq!(changed_color_positions(&EXAMPLE), [8, 14]);
        assert_eq!(command(&changes).unwrap()[1..], EXAMPLE);
        assert_eq!(command(&[]), Some(Vec::new()));
        // What ends in the middle gives the part that is whole.
        for end in 0..EXAMPLE.len() {
            let whole = usize::from(end >= 18);
            assert_eq!(line_changes(&EXAMPLE[..end]).len(), whole, "{end}");
            assert_eq!(changed_color_positions(&EXAMPLE[..end]).len(), whole * 2);
        }
    }

    /// Six columns, four lines from column 100, line 50 on, all of value 1; lines 51 and 52 change at column 102 and
    /// back at column 104.
    fn unit() -> DecodedSpu {
        let column = |column, color, alpha| ColumnChange {
            column,
            colors: [0, color, 0, 0],
            alpha: [0, alpha, 0, 0],
        };
        DecodedSpu {
            bitmap: Bitmap {
                width: 6,
                height: 4,
                pixels: vec![1; 24],
            },
            params: SpuParams {
                x: 100,
                y: 50,
                colors: [0, 2, 0, 0],
                alpha: [0, 15, 0, 0],
                forced: false,
                stop_delay: Some(100),
            },
            changes: vec![LineChange {
                first: 51,
                last: 52,
                columns: vec![column(102, 7, 9), column(104, 2, 15)],
            }],
        }
    }

    #[test]
    fn a_unit_shows_its_colour_changes_where_they_are() {
        let unit = unit();
        let encoded = unit.encode().unwrap();
        assert_eq!(decode_spu(&encoded).unwrap(), unit);
        let (plain, changed) = ([0x2F; 6], [0x2F, 0x2F, 0x79, 0x79, 0x2F, 0x2F]);
        assert_eq!(unit.shown(), [plain, changed, changed, plain].concat());
        // Any damage is an error or another picture, never a panic.
        for at in 0..encoded.len() {
            for flip in [0x01, 0x0F, 0x5A, 0xF0, 0xFF] {
                let mut damaged = encoded.clone();
                damaged[at] ^= flip;
                if let Ok(unit) = decode_spu(&damaged) {
                    assert_eq!(unit.shown().len(), unit.bitmap.pixels.len());
                }
            }
        }
    }

    /// A unit may change its colours while it is up (it fades out, or its words light up in turn): it counts as what
    /// it shows the longest, not as what it shows last (a faded one showed nothing).
    #[test]
    fn a_unit_that_fades_is_what_it_shows_the_longest() {
        let mut unit = unit();
        unit.changes.clear();
        unit.params.stop_delay = None;
        let mut bytes = unit.encode().unwrap();
        // Two more control sequences, after the first one: half the contrast from 80 on, none from 90 on; the third
        // one ends the display at 100.
        let first = usize::from(u16::from_be_bytes([bytes[2], bytes[3]]));
        let mut sequences = Vec::new();
        for (delay, command) in [
            (80u16, vec![4, 0, 0x70]),
            (90, vec![4, 0, 0]),
            (100, vec![2]),
        ] {
            sequences.push((delay, command));
        }
        let mut last = first;
        for (delay, command) in sequences {
            let at = bytes.len();
            let at_bytes = u16::try_from(at).unwrap().to_be_bytes();
            bytes[last + 2..last + 4].copy_from_slice(&at_bytes);
            bytes.extend(delay.to_be_bytes());
            bytes.extend(at_bytes);
            bytes.extend(command);
            bytes.push(0xFF);
            last = at;
        }
        let size = u16::try_from(bytes.len()).unwrap().to_be_bytes();
        bytes[..2].copy_from_slice(&size);
        let found = decode_spu(&bytes).unwrap();
        assert_eq!(found.params.alpha, [0, 15, 0, 0]);
        assert_eq!(found.params.stop_delay, Some(100));
        // M6.943: and what it shows one after another.
        let looks: Vec<(u16, [u8; 4])> = crate::decode_looks(&bytes)
            .unwrap()
            .iter()
            .map(|look| (look.delay, look.alpha))
            .collect();
        assert_eq!(
            looks,
            [(0, [0, 15, 0, 0]), (80, [0, 7, 0, 0]), (90, [0, 0, 0, 0])]
        );
    }
}
