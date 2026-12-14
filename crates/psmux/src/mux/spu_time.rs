//! When a subpicture unit leaves the screen, from its control sequences (dvd.sourceforge.net/dvdinfo, spu.html): the NAV
//! packs tell where the unit on the screen at a VOBU's start is (M6.913).

/// The 90 kHz ticks of one step of a control sequence's delay.
const DELAY_STEP: i64 = 1024;
/// STP_DSP: the display stops.
const STOP_DISPLAY: u8 = 0x02;
/// The most control sequences followed.
const MAX_SEQUENCES: usize = 4096;

/// How long after its PTS the unit `data` is taken off the screen (90 kHz); `None` when it says no time (it stays until
/// the next unit).
pub(crate) fn hidden_after(data: &[u8]) -> Option<i64> {
    let word = |at: usize| -> Option<usize> {
        Some(usize::from(u16::from_be_bytes([
            *data.get(at)?,
            *data.get(at.checked_add(1)?)?,
        ])))
    };
    let mut at = word(2)?;
    for _ in 0..MAX_SEQUENCES {
        let delay = word(at)?;
        let next = word(at.checked_add(2)?)?;
        let mut command = at.checked_add(4)?;
        loop {
            // Each command's length: the colors and contrasts two bytes, the area six, the lines' places four, the
            // changes of color within the picture as long as they say.
            let length = match *data.get(command)? {
                STOP_DISPLAY => return i64::try_from(delay).ok()?.checked_mul(DELAY_STEP),
                0x00 | 0x01 => 1,
                0x03 | 0x04 => 3,
                0x05 => 7,
                0x06 => 5,
                0x07 => word(command.checked_add(1)?)?.checked_add(1)?,
                _ => break,
            };
            command = command.checked_add(length)?;
        }
        // The last one points at itself.
        if next <= at {
            return None;
        }
        at = next;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::hidden_after;
    use disccraft_spu::{Bitmap, SpuParams, encode_spu, spu_delay_from_90k};

    #[test]
    fn the_end_of_the_display_is_read_from_the_control_sequences() {
        let bitmap = Bitmap {
            width: 16,
            height: 4,
            pixels: vec![1; 64],
        };
        let unit = |stop_delay: Option<u16>| {
            let params = SpuParams {
                x: 100,
                y: 100,
                colors: [0, 1, 2, 3],
                alpha: [0, 15, 15, 15],
                forced: false,
                stop_delay,
            };
            encode_spu(&bitmap, &params).unwrap()
        };
        for shown in [45_000_u32, 180_000, 5_000_000] {
            let unit = unit(Some(spu_delay_from_90k(shown)));
            let hidden = hidden_after(&unit).unwrap();
            assert!(
                (hidden - i64::from(shown)).abs() <= 1024,
                "{shown}: {hidden}"
            );
        }
        let unit = unit(None);
        assert_eq!(hidden_after(&unit), None);
        // Broken units say nothing, and do not stop it.
        for len in 0..unit.len() {
            assert_eq!(hidden_after(&unit[..len]), None);
        }
        assert_eq!(hidden_after(&[0, 8, 0, 4, 0, 0, 0, 4]), None);
    }
}
