//! Menu palette helpers.

use crate::HighlightLayer;
use disccraft_project::{Menu, opacity_to_contrast};
use std::collections::VecDeque;

/// Packs RGB into a BT.601 studio-range YCrCb entry.
///
/// The returned value is packed as `0x00_YY_CR_CB`.
pub fn ycrcb_entry(rgb: [u8; 3]) -> u32 {
    let [r, g, b] = rgb;

    let rf = f64::from(r);
    let gf = f64::from(g);
    let bf = f64::from(b);

    let y = 16.0 + (219.0 / 255.0) * (0.299 * rf + 0.587 * gf + 0.114 * bf);
    let cb = 128.0 + (224.0 / 255.0) * (-0.168736 * rf - 0.331264 * gf + 0.5 * bf);
    let cr = 128.0 + (224.0 / 255.0) * (0.5 * rf - 0.418688 * gf - 0.081312 * bf);

    let y = to_u8(y);
    let cb = to_u8(cb);
    let cr = to_u8(cr);

    (u32::from(y) << 16) | (u32::from(cr) << 8) | u32::from(cb)
}

/// Palette entries of a highlight group's selected and activated colours (group 1: 1 and 2, group 2: 4 and 5,
/// group 3: 6 and 7; 0 is black and 3 the text colour).
pub(crate) const GROUP_ENTRIES: [(usize, usize); 3] = [(1, 2), (4, 5), (6, 7)];

/// Palette entry of the normal colour (Encore's 標準グループ): the highlight frame of a button that is neither
/// selected nor activated.
pub const NORMAL_ENTRY: u8 = 8;

/// The 16-entry CLUT: 0 black, 3 the text colour, each highlight group's selected / activated colour, and the
/// normal colour (entry 8).
pub(crate) fn build(menu: &Menu) -> [u32; 16] {
    let mut palette = [0u32; 16];

    if let Some(slot) = palette.get_mut(0) {
        *slot = ycrcb_entry([0, 0, 0]);
    }
    if let Some(slot) = palette.get_mut(3) {
        *slot = ycrcb_entry(menu.text_color);
    }
    let set = menu.color_set_or_default();
    for (group, (selected, activated)) in set.groups.iter().zip(GROUP_ENTRIES) {
        if let Some(slot) = palette.get_mut(selected) {
            *slot = ycrcb_entry(group.selected);
        }
        if let Some(slot) = palette.get_mut(activated) {
            *slot = ycrcb_entry(group.activated_look().0);
        }
    }
    if let Some(slot) = palette.get_mut(usize::from(NORMAL_ENTRY)) {
        *slot = ycrcb_entry(set.normal.color);
    }

    palette
}

/// The DVD colours of a menu's highlight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DvdColors {
    /// The 16-entry CLUT.
    pub(crate) palette: [u32; 16],
    /// The SL_COLI of highlight groups 1 to 3.
    pub(crate) color_sets: [[u8; 8]; 3],
    /// The palette entry of each pixel value (0 to 3) in the normal state.
    pub(crate) normal_entries: [u8; 4],
    /// The contrast (0 to 15) of each pixel value in the normal state; 0 hides it.
    pub(crate) normal_contrasts: [u8; 4],
}

/// The DVD colours of `menu` whose highlight is `layer`. Colour 1 (pixel value 1, the pattern pixels) has the fixed
/// entries of [`build`]; colours 2 and 3 (values 2 and 3, the emphasis pixels 1 and 2 of a subpicture's `(=2)` /
/// `(=3)` layers), when the layer has them, take the entries left (9 to 15, then those of the highlight groups no
/// button uses), sharing an entry with the same colour. An unseen colour (opacity 0) takes no entry. When the 16
/// entries run out this way, [`seen_colors`] gives them only to the colours that are seen.
pub(crate) fn dvd_colors(menu: &Menu, layer: &HighlightLayer) -> DvdColors {
    let set = menu.color_set_or_default();
    let mut colors = DvdColors {
        palette: build(menu),
        color_sets: color_sets(menu),
        normal_entries: [0, NORMAL_ENTRY, 3, 3],
        normal_contrasts: [0, opacity_to_contrast(set.normal.opacity), 0, 0],
    };
    let mut used_groups = [false; 3];
    for button in &menu.buttons {
        if let Some(used) = used_groups.get_mut(usize::from(button.highlight_group.clamp(1, 3) - 1))
        {
            *used = true;
        }
    }
    let mut entries = Entries::new(used_groups);
    for n in [2_u8, 3] {
        if !layer.pixels.contains(&n) {
            continue;
        }
        for (index, group) in set.groups.iter().enumerate() {
            if !used_groups.get(index).copied().unwrap_or(false) {
                continue;
            }
            let Some(sl_coli) = colors.color_sets.get_mut(index) else {
                continue;
            };
            let (selection, action) = sl_coli.split_at_mut(4);
            for (half, (color, opacity)) in [
                (selection, group.selected_color(n)),
                (action, group.activated_color(n)),
            ] {
                let contrast = opacity_to_contrast(opacity);
                let entry = entries.take(&mut colors.palette, color, contrast);
                set_emphasis(half, n, entry, contrast);
            }
        }
        let normal = set.normal_color(n);
        let contrast = opacity_to_contrast(normal.opacity);
        let entry = entries.take(&mut colors.palette, normal.color, contrast);
        if let (Some(slot), Some(alpha)) = (
            colors.normal_entries.get_mut(usize::from(n)),
            colors.normal_contrasts.get_mut(usize::from(n)),
        ) {
            *slot = entry;
            *alpha = contrast;
        }
    }
    if entries.short {
        seen_colors(menu, layer)
    } else {
        colors
    }
}

/// M6.894: the DVD colours of a menu that needs more entries than [`dvd_colors`] has left beside the fixed ones: each
/// colour that is seen has an entry — that of a highlight group a button uses, of a pixel value one of the group's
/// buttons has, and the normal ones, all only where their opacity is not 0 — and no entry goes to anything else. If
/// that is still more than 16 colours, the most alike share one, of two the one named first: selected before activated
/// before normal.
fn seen_colors(menu: &Menu, layer: &HighlightLayer) -> DvdColors {
    let set = menu.color_set_or_default();
    let values = group_values(menu, layer);
    let has = |group: usize, n: u8| {
        values
            .get(group)
            .and_then(|values| values.get(usize::from(n)))
            .copied()
            .unwrap_or(false)
    };
    // The colours in the order of their weight.
    let mut seen: Vec<(Shown, u32, u8)> = Vec::new();
    for activated in [false, true] {
        for n in 1..=3 {
            for (index, group) in set.groups.iter().enumerate() {
                let (color, opacity) = if activated {
                    group.activated_color(n)
                } else {
                    group.selected_color(n)
                };
                if has(index, n) {
                    let shown = Shown::Group(index, activated, n);
                    seen.push((shown, ycrcb_entry(color), opacity_to_contrast(opacity)));
                }
            }
        }
    }
    for n in 1..=3 {
        let normal = set.normal_color(n);
        if layer.pixels.contains(&n) {
            seen.push((
                Shown::Normal(n),
                ycrcb_entry(normal.color),
                opacity_to_contrast(normal.opacity),
            ));
        }
    }
    seen.retain(|(_, _, contrast)| *contrast > 0);

    // The entries, and which one each colour has.
    let mut palette: Vec<u32> = Vec::new();
    let mut entry_of: Vec<usize> = Vec::new();
    for (_, value, _) in &seen {
        let known = palette.iter().position(|entry| entry == value);
        entry_of.push(known.unwrap_or_else(|| {
            palette.push(*value);
            palette.len() - 1
        }));
    }
    while palette.len() > 16 {
        let mut alike = (u32::MAX, 0, 1);
        for (second, value) in palette.iter().enumerate() {
            for (first, other) in palette.iter().enumerate().take(second) {
                alike = alike.min((distance(*other, *value), first, second));
            }
        }
        let (_, first, second) = alike;
        let _ = palette.remove(second);
        for entry in &mut entry_of {
            match (*entry).cmp(&second) {
                std::cmp::Ordering::Equal => *entry = first,
                std::cmp::Ordering::Greater => *entry -= 1,
                std::cmp::Ordering::Less => {}
            }
        }
    }

    let mut colors = DvdColors {
        palette: [ycrcb_entry([0, 0, 0]); 16],
        color_sets: [[0; 8]; 3],
        normal_entries: [0; 4],
        normal_contrasts: [0; 4],
    };
    // From entry 1 on; entry 0, that of the pixels nothing is drawn on, is the last to be used.
    let number = |entry: usize| entry.saturating_add(1) % 16;
    for (entry, value) in palette.iter().enumerate() {
        if let Some(slot) = colors.palette.get_mut(number(entry)) {
            *slot = *value;
        }
    }
    for ((shown, _, contrast), entry) in seen.into_iter().zip(entry_of) {
        // Entries are below 16.
        let entry = u8::try_from(number(entry)).unwrap_or(0);
        match shown {
            Shown::Group(group, activated, n) => {
                if let Some(sl_coli) = colors.color_sets.get_mut(group) {
                    let (selection, action) = sl_coli.split_at_mut(4);
                    let half = if activated { action } else { selection };
                    if n == 1 {
                        set_nibble(half, 1, 4, entry);
                        set_nibble(half, 3, 4, contrast);
                    } else {
                        set_emphasis(half, n, entry, contrast);
                    }
                }
            }
            Shown::Normal(n) => {
                if let (Some(slot), Some(alpha)) = (
                    colors.normal_entries.get_mut(usize::from(n)),
                    colors.normal_contrasts.get_mut(usize::from(n)),
                ) {
                    *slot = entry;
                    *alpha = contrast;
                }
            }
        }
    }
    colors
}

/// Where a highlight colour is seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// On the buttons of a highlight group (its index), selected or activated (`true`): pixel value 1 to 3.
    Group(usize, bool, u8),
    /// On every button in the normal state: pixel value 1 to 3.
    Normal(u8),
}

/// Which pixel values the highlights of each highlight group's buttons have (by group and value).
fn group_values(menu: &Menu, layer: &HighlightLayer) -> [[bool; 4]; 3] {
    // (A DVD's button reaches the even line and column around its rectangle.)
    const AROUND: u16 = 2;
    let mut values = [[false; 4]; 3];
    let width = usize::from(layer.width);
    for button in &menu.buttons {
        let Some(values) = values.get_mut(usize::from(button.highlight_group.clamp(1, 3) - 1))
        else {
            continue;
        };
        let rect = button.rect;
        let span = |from: u16, size: u16, layer_from: u16, layer_size: u16| {
            let start = from.saturating_sub(AROUND).max(layer_from) - layer_from;
            let end = from
                .saturating_add(size)
                .saturating_add(AROUND)
                .saturating_sub(layer_from);
            usize::from(start)..usize::from(end.min(layer_size))
        };
        let columns = span(rect.x, rect.w, layer.x, layer.width);
        for row in span(rect.y, rect.h, layer.y, layer.height) {
            let line = row
                .checked_mul(width)
                .and_then(|start| layer.pixels.get(start..start.checked_add(width)?))
                .and_then(|line| line.get(columns.clone()));
            for &n in line.unwrap_or_default() {
                if let Some(value) = values.get_mut(usize::from(n)) {
                    *value = true;
                }
            }
        }
    }
    values
}

/// Sets the four bits of byte `at` of `half` from bit `shift` on (0 or 4) to `value`.
fn set_nibble(half: &mut [u8], at: usize, shift: u8, value: u8) {
    let keep = if shift == 4 { 0x0F } else { 0xF0 };
    if let Some(byte) = half.get_mut(at) {
        *byte = (*byte & keep) | ((value & 0x0F) << shift);
    }
}

/// Point the emphasis pixels of colour `n` (2: emphasis 1, the low nibbles; 3: emphasis 2, the high nibbles) of one
/// half of an SL_COLI (colours in byte 0, contrasts in byte 2) at `entry` with `contrast`.
fn set_emphasis(half: &mut [u8], n: u8, entry: u8, contrast: u8) {
    let shift = if n == 3 { 4 } else { 0 };
    set_nibble(half, 0, shift, entry);
    set_nibble(half, 2, shift, contrast);
}

/// The CLUT entries colours 2 and 3 can use.
struct Entries {
    /// Entries holding a colour that is shown.
    used: Vec<usize>,
    /// Entries still free.
    free: VecDeque<usize>,
    /// A colour found no entry of its own.
    short: bool,
}

impl Entries {
    fn new(used_groups: [bool; 3]) -> Self {
        let mut used = vec![0, 3, usize::from(NORMAL_ENTRY)];
        let mut free: VecDeque<usize> = (usize::from(NORMAL_ENTRY) + 1..16).collect();
        for ((selected, activated), in_use) in GROUP_ENTRIES.into_iter().zip(used_groups) {
            if in_use {
                used.extend([selected, activated]);
            } else {
                free.extend([selected, activated]);
            }
        }
        Self {
            used,
            free,
            short: false,
        }
    }

    /// The entry for `color`: one already holding it or a free one; entry 0 when it is not seen, or when none is left
    /// (`short`).
    fn take(&mut self, palette: &mut [u32; 16], color: [u8; 3], contrast: u8) -> u8 {
        if contrast == 0 {
            return 0;
        }
        let value = ycrcb_entry(color);
        let entry = if let Some(&entry) = self
            .used
            .iter()
            .find(|&&entry| palette.get(entry) == Some(&value))
        {
            entry
        } else if let Some(entry) = self.free.pop_front() {
            if let Some(slot) = palette.get_mut(entry) {
                *slot = value;
            }
            self.used.push(entry);
            entry
        } else {
            self.short = true;
            0
        };
        // Entries are below 16.
        u8::try_from(entry).unwrap_or(0)
    }
}

/// The squared distance of two packed YCrCb entries.
fn distance(a: u32, b: u32) -> u32 {
    [16_u32, 8, 0]
        .iter()
        .map(|shift| {
            let d = ((a >> shift) & 0xFF).abs_diff((b >> shift) & 0xFF);
            d * d
        })
        .sum()
}

/// The three SL_COLI entries: selection colour / contrast and action colour / contrast, each pointing at the
/// group's palette entries with the group's opacities (emphasis pixels keep the text colour, entry 3).
pub(crate) fn color_sets(menu: &Menu) -> [[u8; 8]; 3] {
    let colors = menu.color_set_or_default();
    let mut sets = [[0u8; 8]; 3];
    for ((set, (selected, activated)), group) in
        sets.iter_mut().zip(GROUP_ENTRIES).zip(colors.groups)
    {
        // `as` is exact: the entries are below 16.
        let selected = (selected as u8) << 4;
        let activated = (activated as u8) << 4;
        let selected_contrast = opacity_to_contrast(group.selected_opacity) << 4;
        let activated_contrast = opacity_to_contrast(group.activated_look().1) << 4;
        *set = [
            0x33,
            selected,
            0x00,
            selected_contrast,
            0x33,
            activated,
            0x00,
            activated_contrast,
        ];
    }
    sets
}

fn to_u8(value: f64) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::{NORMAL_ENTRY, build, color_sets, dvd_colors, ycrcb_entry};
    use crate::HighlightLayer;
    use disccraft_project::{ColorSet, GroupColor, HighlightGroup, Menu, NormalColor, Project};

    fn plain_menu() -> Option<Menu> {
        let mut project = Project::default();
        let id = project.add_menu(None).ok()?;
        project.menu(id).cloned()
    }

    fn menu_with(set: ColorSet) -> Option<Menu> {
        let mut menu = plain_menu()?;
        menu.color_set = Some(set);
        Some(menu)
    }

    #[test]
    fn opacities_set_the_contrasts_and_the_check_box_the_activated_entry()
    -> Result<(), &'static str> {
        let mut group = HighlightGroup::new([255, 0, 0], [0, 0, 255]);
        group.selected_opacity = 47;
        group.activated_opacity = 0;
        let mut same = group;
        same.same_activated = true;
        let menu = menu_with(ColorSet {
            groups: [group, same, HighlightGroup::new([1, 1, 1], [2, 2, 2])],
            normal: NormalColor {
                color: [0, 255, 0],
                opacity: 100,
            },
            normal_more: None,
        })
        .ok_or("menu")?;
        let sets = color_sets(&menu);
        assert_eq!(sets[0], [0x33, 0x10, 0x00, 0x70, 0x33, 0x20, 0x00, 0x00]);
        // "Same as selected": the activated contrast is the selected one, and its entry holds the selected colour.
        assert_eq!(sets[1][7], 0x70);
        let palette = build(&menu);
        assert_eq!(palette[5], ycrcb_entry([255, 0, 0]));
        assert_eq!(palette[usize::from(NORMAL_ENTRY)], ycrcb_entry([0, 255, 0]));
        let layer = layer(&[0, 1]);
        assert_eq!(dvd_colors(&menu, &layer).normal_contrasts, [0, 15, 0, 0]);
        let plain = plain_menu().ok_or("menu")?;
        assert_eq!(dvd_colors(&plain, &layer).normal_contrasts, [0, 0, 0, 0]);
        Ok(())
    }

    fn layer(pixels: &[u8]) -> HighlightLayer {
        HighlightLayer {
            x: 0,
            y: 0,
            width: u16::try_from(pixels.len()).unwrap_or(1),
            height: 1,
            pixels: pixels.to_vec(),
            coverage: pixels
                .iter()
                .map(|&p| if p > 0 { 255 } else { 0 })
                .collect(),
        }
    }

    #[test]
    fn colours_two_and_three_take_the_free_entries() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let id = project.add_menu(None)?;
        project.add_button(id, "A".to_owned(), None, disccraft_project::Link::Stop)?;
        let mut menu = project.menu(id).cloned().ok_or("menu")?;
        let mut group = HighlightGroup::new([255, 0, 0], [0, 0, 255]);
        group.more = Some([
            GroupColor {
                selected: [0, 255, 0],
                selected_opacity: 100,
                activated: [0, 0, 255],
                activated_opacity: 0,
            },
            GroupColor {
                selected: [10, 20, 30],
                selected_opacity: 47,
                activated: [255, 0, 0],
                activated_opacity: 100,
            },
        ]);
        menu.color_set = Some(ColorSet {
            groups: [group; 3],
            normal: NormalColor::default(),
            normal_more: Some([
                NormalColor {
                    color: [7, 7, 7],
                    opacity: 100,
                },
                NormalColor::default(),
            ]),
        });

        // Without colours 2 and 3 in the highlight, nothing changes.
        let plain = dvd_colors(&menu, &layer(&[0, 1, 1]));
        assert_eq!(plain.palette, build(&menu));
        assert_eq!(plain.color_sets, color_sets(&menu));

        let colors = dvd_colors(&menu, &layer(&[0, 1, 2, 3]));
        let [selection_e, _, selection_c, _, action_e, _, action_c, _] = colors.color_sets[0];
        // Colour 2 first: selected green in a new entry (9), activated unseen (entry 0, contrast 0), normal grey in
        // the next (10). Then colour 3: selected in 11 at 47 % (contrast 7), activated red sharing group 1's
        // selected entry (1), normal unseen.
        assert_eq!(selection_e, 0xB9);
        assert_eq!(selection_c, 0x7F);
        assert_eq!(colors.palette[9], ycrcb_entry([0, 255, 0]));
        assert_eq!(colors.palette[10], ycrcb_entry([7, 7, 7]));
        assert_eq!(colors.palette[11], ycrcb_entry([10, 20, 30]));
        assert_eq!(action_e, 0x10);
        assert_eq!(action_c, 0xF0);
        assert_eq!(colors.normal_entries, [0, NORMAL_ENTRY, 10, 0]);
        assert_eq!(colors.normal_contrasts, [0, 0, 15, 0]);
        // Groups no button uses are left alone.
        assert_eq!(colors.color_sets[1], color_sets(&menu)[1]);
        Ok(())
    }

    /// The palette values and contrasts of pixel values 1 to 3 in one half of an SL_COLI.
    fn half(palette: &[u32; 16], half: &[u8]) -> [(u32, u8); 3] {
        let at = |byte: u8| palette[usize::from(byte & 15)];
        [
            (at(half[1] >> 4), half[3] >> 4),
            (at(half[0]), half[2] & 15),
            (at(half[0] >> 4), half[2] >> 4),
        ]
    }

    /// M6.894: with three highlight groups the fixed entries left seven for colours 2 and 3, and what came after took
    /// the nearest colour there was, though the palette had room: colours nobody sees had entries of their own.
    #[test]
    fn every_seen_colour_has_an_entry() -> Result<(), Box<dyn std::error::Error>> {
        let shade =
            |group: u8, activated: u8, n: u8| [40 + 70 * group, 120 * activated, 80 * (n - 1)];
        let group = |g: u8| {
            let mut group = HighlightGroup::new(shade(g, 0, 1), shade(g, 1, 1));
            group.more = Some([2, 3].map(|n| GroupColor {
                selected: shade(g, 0, n),
                selected_opacity: 100,
                activated: shade(g, 1, n),
                activated_opacity: 60,
            }));
            group
        };
        let set = |normal: u8| ColorSet {
            groups: [group(0), group(1), group(2)],
            normal: NormalColor {
                color: [255, 255, 255],
                opacity: normal,
            },
            normal_more: Some(
                [NormalColor {
                    color: [0, 255, 0],
                    opacity: 0,
                }; 2],
            ),
        };
        let mut project = Project::default();
        let id = project.add_menu(None)?;
        for button in 0..3 {
            let rect = disccraft_project::Rect {
                x: 100 * button,
                y: 0,
                w: 10,
                h: 1,
            };
            let _ = project.add_button(id, "A".to_owned(), None, disccraft_project::Link::Stop)?;
            let menu = project.menu_mut(id).ok_or("menu")?;
            let button = menu.buttons.last_mut().ok_or("button")?;
            button.rect = rect;
            button.highlight_group = u8::try_from(rect.x / 100)? + 1;
        }
        // The first two buttons with all three colours, the third with colour 1 alone: 14 colours, and the normal one.
        let mut pixels = vec![0_u8; 300];
        pixels[..4].copy_from_slice(&[1, 2, 3, 1]);
        pixels[100..104].copy_from_slice(&[1, 2, 3, 1]);
        pixels[200..204].copy_from_slice(&[1, 1, 1, 1]);
        for normal in [0, 47] {
            let menu = project.menu_mut(id).ok_or("menu")?;
            menu.color_set = Some(set(normal));
            let colors = dvd_colors(menu, &layer(&pixels));
            for (index, values) in [(0_u8, 3_u8), (1, 3), (2, 1)] {
                let sl_coli = &colors.color_sets[usize::from(index)];
                for (activated, contrasts) in [(0_u8, [15, 15, 15]), (1, [15, 9, 9])] {
                    let from = usize::from(activated) * 4;
                    let found = half(&colors.palette, &sl_coli[from..from + 4]);
                    for n in 1..=values {
                        let at = usize::from(n - 1);
                        let expected = ycrcb_entry(shade(index, activated, n));
                        assert_eq!(
                            found[at],
                            (expected, contrasts[at]),
                            "{index} {activated} {n}"
                        );
                    }
                }
            }
            let white = usize::from(colors.normal_entries[1]);
            if normal > 0 {
                assert_eq!(colors.palette[white], ycrcb_entry([255, 255, 255]));
            }
            let contrast = disccraft_project::opacity_to_contrast(normal);
            assert_eq!(colors.normal_contrasts, [0, contrast, 0, 0]);
        }

        // All three colours on every button are 18: the selected ones keep their own.
        pixels[200..204].copy_from_slice(&[1, 2, 3, 1]);
        let menu = project.menu_mut(id).ok_or("menu")?;
        let colors = dvd_colors(menu, &layer(&pixels));
        for index in 0..3_u8 {
            let found = half(&colors.palette, &colors.color_sets[usize::from(index)][..4]);
            for n in 1..=3 {
                assert_eq!(found[usize::from(n - 1)].0, ycrcb_entry(shade(index, 0, n)));
            }
        }
        let mut held = colors.palette.to_vec();
        held.sort_unstable();
        held.dedup();
        assert_eq!(held.len(), 16);
        Ok(())
    }
}
