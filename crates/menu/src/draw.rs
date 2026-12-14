//! Drawing helpers for menu frames.

use crate::made_pictures::{Made, Part, picture};
use crate::{MenuError, families};
use disccraft_photo::{
    PsdAntialias, PsdCaps, PsdCharStyle, PsdScript, PsdShadow, PsdText, PsdTextAlign,
};
use disccraft_project::{
    AssetId, Button, DropShadow, MAX_TEXT_SCALE, MAX_TEXT_SIZE, MIN_TEXT_SCALE, MIN_TEXT_SIZE,
    Menu, MenuBackground, MenuText, Orientation, Project, Rect, SpanStyle, TextAntialias, TextCaps,
    TextFormat, TextScript,
};
use filmcraft_text::{
    Caps, Layout, Mask, ParagraphStyle, StyleRun, TextStyle, layout, layout_rich,
};
use png::{BitDepth, ColorType, Decoder, Transformations};
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

const MAX_IMAGE_DIMENSION: usize = 8192;

pub(crate) struct SourceImage {
    pub(crate) data: Vec<u8>,
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) channels: usize,
}

pub(crate) fn new_frame(width: u16, height: u16) -> Result<Vec<u8>, MenuError> {
    let w = usize::from(width);
    let h = usize::from(height);
    let len = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| MenuError::Invalid("frame too large".to_string()))?;

    Ok(vec![0u8; len])
}

pub(crate) fn draw_background(
    project: &Project,
    menu: &Menu,
    width: u16,
    height: u16,
    rgb: &mut [u8],
) -> Result<(), MenuError> {
    match &menu.background {
        MenuBackground::Color { color } => {
            fill_color(rgb, *color);
            Ok(())
        }
        MenuBackground::Image { asset } => {
            // A PSD whose buttons are drawn one by one (M10.27 by page, M6.517 every one): the layers that are no
            // button sets, under them.
            let pages =
                document_pages(project, menu)?.filter(|pages| button_page(menu, pages).is_some());
            let found = project
                .assets
                .get(asset)
                .ok_or_else(|| MenuError::Invalid("background asset does not exist".to_string()))?;
            let made = match &pages {
                Some(_) => Made::Part {
                    over_video: false,
                    part: Part::Shared,
                },
                None => Made::Background {
                    opaque: found.ignore_alpha,
                },
            };
            // M6.1012: the photo behind a menu was read, decoded and made the frame's size each time the menu was drawn.
            let size = (usize::from(width), usize::from(height));
            let frame = picture(Path::new(&found.path), made, size, || {
                let source = match &pages {
                    Some(pages) => rgba_source(pages.shared.clone())?,
                    None => load_image(project, *asset, width, height)?,
                };
                let mut data = new_frame(width, height)?;
                scale_bilinear(&source, width, height, &mut data);
                Ok(SourceImage {
                    data,
                    width: size.0,
                    height: size.1,
                    channels: 3,
                })
            })?;
            if rgb.len() == frame.data.len() {
                rgb.copy_from_slice(&frame.data);
            }
            Ok(())
        }
        // Motion menus get their frames from the caller (render_menu_over); a still render shows black.
        MenuBackground::Video { .. } => {
            fill_color(rgb, [0, 0, 0]);
            Ok(())
        }
    }
}

/// Draws over the frame the button sets of the menu's page of its PSD background (M10.27: page 0 the top level's
/// buttons, page n the n-th `(#)` group), each where its button is now (M6.517): Encore's button set, whose layers
/// move and scale with the button (they stayed where the PSD had them when the button was moved or resized, the
/// video frame away from the video). A set whose button is mirrored or turned is drawn so too (M6.535: it stayed
/// upright while the button's highlight and video turned), its video frame turned with the button's video. A set
/// whose button is gone stays where the PSD has it. Nothing for a menu whose background is no PSD.
pub(crate) fn draw_psd_page(
    project: &Project,
    menu: &Menu,
    width: u16,
    height: u16,
    rgb: &mut [u8],
) -> Result<(), MenuError> {
    let Some(pages) = document_pages(project, menu)? else {
        return Ok(());
    };
    let Some(page) = button_page(menu, &pages) else {
        return Ok(());
    };
    let (Some(sets), Some(document)) = (pages.buttons.get(page), Document::of(project, menu))
    else {
        return Ok(());
    };
    let canvas = (pages.shared.width, pages.shared.height);
    for (number, set) in sets.iter().enumerate() {
        // M6.579: a copy of a PSD button refers to the same set and draws it at its own place.
        let buttons = set_buttons(menu, set);
        let drawn: Vec<Option<&Button>> = if buttons.is_empty() {
            vec![None]
        } else {
            buttons.into_iter().map(Some).collect()
        };
        for button in drawn {
            let set = (set, page, number);
            draw_set(&document, set, button, canvas, (width, height), rgb)?;
        }
    }
    Ok(())
}

/// The layered document a menu is drawn from, for its parts ([`Document::draw`]).
struct Document<'a> {
    file: &'a Path,
    over_video: bool,
}

impl<'a> Document<'a> {
    fn of(project: &'a Project, menu: &Menu) -> Option<Self> {
        let asset = project.assets.get(&menu.background.document()?)?;
        Some(Self {
            file: Path::new(&asset.path),
            over_video: matches!(menu.background, MenuBackground::Video { .. }),
        })
    }

    /// Draws `part` of it, whose picture is `image`, stretched over `place` of a `frame` ([`blend_scaled_into`]). Its
    /// picture of that size is kept ([`crate::made_pictures`]).
    fn draw(
        &self,
        part: Part,
        image: &disccraft_photo::Image8,
        place: Rect,
        frame: (u16, u16),
        rgb: &mut [u8],
    ) -> Result<(), MenuError> {
        let size = (usize::from(place.w), usize::from(place.h));
        let made = Made::Part {
            over_video: self.over_video,
            part,
        };
        let scaled = picture(self.file, made, size, || {
            let source = rgba_source(image.clone())?;
            Ok(if (source.width, source.height) == size {
                source
            } else {
                crate::graphic::scaled_rgba(&source, size.0, size.1).unwrap_or(source)
            })
        })?;
        blend_scaled_into(&scaled, place, frame.0, frame.1, rgb);
        Ok(())
    }

    /// [`Document::draw`] over the whole frame.
    fn draw_whole(
        &self,
        part: Part,
        image: &disccraft_photo::Image8,
        (w, h): (u16, u16),
        rgb: &mut [u8],
    ) -> Result<(), MenuError> {
        self.draw(part, image, Rect { x: 0, y: 0, w, h }, (w, h), rgb)
    }
}

/// Draws one PSD button set (the second of `set`'s numbers on the page of the first) for `button` (at its content box,
/// turned as it is), or where the PSD has it for a set that no button is.
fn draw_set(
    document: &Document<'_>,
    (set, page, number): (&disccraft_photo::PsdButtonPicture, usize, usize),
    button: Option<&Button>,
    canvas: (u32, u32),
    (width, height): (u16, u16),
    rgb: &mut [u8],
) -> Result<(), MenuError> {
    if button.is_some_and(|button| button.hidden) {
        return Ok(());
    }
    let to_frame = |[x, y, w, h]: [u32; 4]| canvas_to_frame([x, y, w, h], canvas, (width, height));
    let (place, frame_place) = match button {
        Some(button) => (button.content_box(), button.thumbnail_placed()),
        None => (
            to_frame(set.bounds),
            set.frame.as_ref().map(|(bounds, _)| to_frame(*bounds)),
        ),
    };
    let turned = button.filter(|button| !button.orientation.is_identity());
    // The video frame under the set's other layers, where the button's video goes: turned as the video is, by
    // the free angle about the content's centre.
    if let (Some((_, frame)), Some(frame_place)) = (&set.frame, frame_place) {
        match turned {
            Some(button) => {
                let frame = rgba_source(frame.clone())?;
                let angle = button.orientation.angle;
                let only_angle = Orientation::default().with_angle(i32::from(angle));
                let moved = turned_place(frame_place, button.content_centre(), angle);
                crate::graphic::blend_oriented_into(
                    &frame,
                    moved,
                    only_angle,
                    (width, height),
                    rgb,
                );
            }
            None => document.draw(
                Part::Frame(page, number),
                frame,
                frame_place,
                (width, height),
                rgb,
            )?,
        }
    }
    match turned {
        Some(button) => crate::graphic::blend_oriented_into(
            &rgba_source(set.picture.clone())?,
            place,
            button.orientation,
            (width, height),
            rgb,
        ),
        None => document.draw(
            Part::Set(page, number),
            &set.picture,
            place,
            (width, height),
            rgb,
        )?,
    }
    Ok(())
}

/// `rect` moved so that its centre is where turning it by `angle` about `pivot` takes it: turned about its own
/// centre after that, it lies as the rect turned about `pivot` does.
fn turned_place(rect: Rect, pivot: (f32, f32), angle: i16) -> Rect {
    let centre = (
        f32::from(rect.x) + f32::from(rect.w) * 0.5,
        f32::from(rect.y) + f32::from(rect.h) * 0.5,
    );
    let (cx, cy) = turned_about(centre, pivot, angle);
    // `as` saturates into the frame's coordinates (a place off the top or left edge stays at it).
    Rect {
        x: (cx - f32::from(rect.w) * 0.5).round().max(0.0) as u16,
        y: (cy - f32::from(rect.h) * 0.5).round().max(0.0) as u16,
        ..rect
    }
}

/// Draws over the button sets the layers of the menu's PSD that lie above them all (M6.536: a shade or a frame over
/// the whole menu was drawn under the buttons), when the PSD is drawn in parts and `shared_drawn` says its picture
/// under the buttons was drawn (not for a pop-up over its title, nor a picture given in place of the background). A
/// still menu drawn whole, as its PSD's picture, has them already.
pub(crate) fn draw_psd_over(
    project: &Project,
    menu: &Menu,
    (width, height): (u16, u16),
    rgb: &mut [u8],
    shared_drawn: bool,
) -> Result<(), MenuError> {
    if !shared_drawn {
        return Ok(());
    }
    let Some(pages) = document_pages(project, menu)? else {
        return Ok(());
    };
    if matches!(menu.background, MenuBackground::Image { .. })
        && button_page(menu, &pages).is_none()
    {
        return Ok(());
    }
    if let (Some(over), Some(document)) = (&pages.over, Document::of(project, menu)) {
        document.draw_whole(Part::Over, over, (width, height), rgb)?;
    }
    Ok(())
}

/// The page of the menu's PSD whose button sets it shows (M6.517): the page it names, or the only page of a PSD
/// without `(#)` groups. `None` for a menu that names no page of a PSD that has pages (drawn whole, as before).
fn button_page(menu: &Menu, pages: &disccraft_photo::PsdPages) -> Option<usize> {
    match menu.psd_page {
        Some(page) => Some(usize::from(page)),
        None if pages.pages.len() == 1 => Some(0),
        None => None,
    }
}

/// The buttons a PSD's button set is: those with its layer id (the button made from it and its copies, M6.579),
/// else (a button from before the ids were kept, M10.49) the only one without an id that has its name.
pub(crate) fn set_buttons<'m>(
    menu: &'m Menu,
    set: &disccraft_photo::PsdButtonPicture,
) -> Vec<&'m Button> {
    if let Some(id) = set.layer_id {
        let with_id: Vec<&Button> = menu
            .buttons
            .iter()
            .filter(|button| button.psd_layer == Some(id))
            .collect();
        if !with_id.is_empty() {
            return with_id;
        }
    }
    let mut named = menu
        .buttons
        .iter()
        .filter(|button| button.psd_layer.is_none() && button.name == set.name);
    match (named.next(), named.next()) {
        (Some(button), None) => vec![button],
        _ => Vec::new(),
    }
}

/// A place on a `canvas` (x, y, width, height) in a `frame` the canvas is stretched over.
fn canvas_to_frame([x, y, w, h]: [u32; 4], canvas: (u32, u32), frame: (u16, u16)) -> Rect {
    let scale = |value: u32, from: u32, to: u16| -> u16 {
        let scaled = u64::from(value) * u64::from(to) / u64::from(from.max(1));
        u16::try_from(scaled).unwrap_or(u16::MAX)
    };
    Rect {
        x: scale(x, canvas.0, frame.0),
        y: scale(y, canvas.1, frame.1),
        w: scale(w, canvas.0, frame.0).max(1),
        h: scale(h, canvas.1, frame.1).max(1),
    }
}

/// Draws a pop-up menu made from a PSD without pages over the picture it is given in place of its background
/// (M6.407): the top level's button sets, as the PSD's page 0. On a Blu-ray disc the title plays under a pop-up, and
/// Encore shows of a pop-up only its button sets and its pages' groups, never the layers outside them, the
/// Background among them (docs/encore-behavior.md 9.20). A pop-up shown by page is [`draw_psd_page`]'s; nothing for
/// any other menu.
pub(crate) fn draw_popup_buttons(
    project: &Project,
    menu: &Menu,
    width: u16,
    height: u16,
    rgb: &mut [u8],
) -> Result<(), MenuError> {
    if !menu.popup
        || menu.psd_page.is_some()
        || !matches!(menu.background, MenuBackground::Image { .. })
    {
        return Ok(());
    }
    let Some(pages) = document_pages(project, menu)? else {
        return Ok(());
    };
    // Its button sets one by one are draw_psd_page's (M6.517).
    if button_page(menu, &pages).is_some() {
        return Ok(());
    }
    if let (Some(buttons), Some(document)) = (pages.pages.first(), Document::of(project, menu)) {
        document.draw_whole(Part::Page(0), buttons, (width, height), rgb)?;
    }
    Ok(())
}

/// Where the menu's page of its PSD background draws (M10.27), in the frame: the bounds of what the page's own
/// layers cover, as [`draw_psd_page`] stretches them; `None` when it draws nothing.
pub(crate) fn psd_page_rect(
    project: &Project,
    menu: &Menu,
    width: u16,
    height: u16,
) -> Option<Rect> {
    let pages = psd_pages(project, menu).ok().flatten()?;
    let page = pages.pages.get(usize::from(menu.psd_page?))?;
    let (w, h) = (
        usize::try_from(page.width).ok()?,
        usize::try_from(page.height).ok()?,
    );
    let mut bounds: Option<(usize, usize, usize, usize)> = None;
    for (index, pixel) in page.rgba.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] == 0 {
            continue;
        }
        let (x, y) = (index % w.max(1), index / w.max(1));
        bounds = Some(match bounds {
            None => (x, y, x, y),
            Some((x1, y1, x2, y2)) => (x1.min(x), y1.min(y), x2.max(x), y2.max(y)),
        });
    }
    let (x1, y1, x2, y2) = bounds?;
    // Stretched to the frame, rounded outwards.
    let scale = |value: usize, from: usize, to: u16| -> u64 {
        u64::try_from(value).unwrap_or(u64::MAX) * u64::from(to)
            / u64::try_from(from.max(1)).unwrap_or(1)
    };
    let left = scale(x1, w, width);
    let top = scale(y1, h, height);
    let right = scale(x2 + 1, w, width)
        .saturating_add(1)
        .min(u64::from(width));
    let bottom = scale(y2 + 1, h, height)
        .saturating_add(1)
        .min(u64::from(height));
    Some(Rect {
        x: u16::try_from(left).ok()?,
        y: u16::try_from(top).ok()?,
        w: u16::try_from(right.saturating_sub(left)).ok()?,
        h: u16::try_from(bottom.saturating_sub(top)).ok()?,
    })
}

/// Whether `menu` is made from a layered document (its background a PSD or PhotoCraft document, or the layers over
/// its motion video, M6.402): its buttons are pictures of that document, highlighted only by their own subpicture
/// layers.
pub(crate) fn is_document_menu(project: &Project, menu: &Menu) -> bool {
    let Some(asset) = menu.background.document() else {
        return false;
    };
    project
        .assets
        .get(&asset)
        .is_some_and(|asset| disccraft_photo::is_document(Path::new(&asset.path)))
}

/// Draws over a motion menu's video frame the layers of the PSD it was made from (M6.402): the PSD without its
/// bottom layer, which the video takes the place of, as Encore draws it; by page, the layers the pages share (the
/// page's own are [`draw_psd_page`]'s). Nothing for a menu without such layers.
pub(crate) fn draw_motion_layers(
    project: &Project,
    menu: &Menu,
    width: u16,
    height: u16,
    rgb: &mut [u8],
) -> Result<(), MenuError> {
    if !matches!(
        menu.background,
        MenuBackground::Video {
            layers: Some(_),
            ..
        }
    ) {
        return Ok(());
    }
    let (Some(pages), Some(document)) =
        (document_pages(project, menu)?, Document::of(project, menu))
    else {
        return Ok(());
    };
    document.draw_whole(Part::Shared, &pages.shared, (width, height), rgb)?;
    // Shown whole: its buttons too (one by one in draw_psd_page, M6.517, but for a PSD with pages that names none).
    if button_page(menu, &pages).is_none()
        && let Some(first) = pages.pages.first()
    {
        document.draw_whole(Part::Page(0), first, (width, height), rgb)?;
    }
    Ok(())
}

/// The pictures by page of the menu's PSD background (M10.27), when the menu names a page and its background is a
/// layered document.
fn psd_pages(
    project: &Project,
    menu: &Menu,
) -> Result<Option<Arc<disccraft_photo::PsdPages>>, MenuError> {
    if menu.psd_page.is_none() {
        return Ok(None);
    }
    document_pages(project, menu)
}

/// The pictures by page of the menu's layered document (a PSD background, or the layers over a motion video without
/// their bottom layer, M6.402); kept for the last few files (a menu is drawn again and again as it is edited, and a
/// motion menu frame by frame).
pub(crate) fn document_pages(
    project: &Project,
    menu: &Menu,
) -> Result<Option<Arc<disccraft_photo::PsdPages>>, MenuError> {
    type Kept = Vec<(
        (std::path::PathBuf, u64, Option<std::time::SystemTime>, bool),
        Arc<disccraft_photo::PsdPages>,
    )>;
    static KEPT: std::sync::Mutex<Kept> = std::sync::Mutex::new(Vec::new());
    let Some(asset) = menu.background.document() else {
        return Ok(None);
    };
    let over_video = matches!(menu.background, MenuBackground::Video { .. });
    let Some(asset) = project.assets.get(&asset) else {
        return Ok(None);
    };
    let path = Path::new(&asset.path);
    if !disccraft_photo::is_document(path) {
        return Ok(None);
    }
    let metadata = std::fs::metadata(path).ok();
    let key = (
        path.to_path_buf(),
        metadata.as_ref().map_or(0, std::fs::Metadata::len),
        metadata.and_then(|metadata| metadata.modified().ok()),
        over_video,
    );
    if let Ok(kept) = KEPT.lock()
        && let Some((_, pages)) = kept.iter().find(|(known, _)| *known == key)
    {
        return Ok(Some(Arc::clone(pages)));
    }
    let loaded = if over_video {
        disccraft_photo::load_menu_pages_over_video(path)
    } else {
        disccraft_photo::load_menu_pages(path)
    };
    let pages = Arc::new(loaded.map_err(|error| MenuError::Invalid(error.to_string()))?);
    if let Ok(mut kept) = KEPT.lock() {
        kept.retain(|(known, _)| known.0 != key.0 || known.3 != key.3);
        kept.push((key, Arc::clone(&pages)));
        if kept.len() > 4 {
            let _ = kept.remove(0);
        }
    }
    Ok(Some(pages))
}

/// Draws the RGBA picture `src` stretched over `place` of a `frame_w` x `frame_h` frame onto `rgb` by its opacity
/// ([`crate::graphic::scaled_rgba`], on premultiplied colours so transparent pixels do not darken the edges); what falls
/// outside the frame is left out.
fn blend_scaled_into(src: &SourceImage, place: Rect, frame_w: u16, frame_h: u16, rgb: &mut [u8]) {
    if src.channels != 4 || src.width == 0 || src.height == 0 {
        return;
    }
    let (dst_w, dst_h) = (usize::from(place.w), usize::from(place.h));
    // M6.819: made the place's size with the filter the menu's background is, then drawn pixel by pixel: sampled two by
    // two, the buttons and layers of a PSD larger than the disc's picture had jagged edges and broken thin lines.
    let scaled = ((src.width, src.height) != (dst_w, dst_h))
        .then(|| crate::graphic::scaled_rgba(src, dst_w, dst_h))
        .flatten();
    let src = scaled.as_ref().unwrap_or(src);
    let (frame_w, frame_h) = (usize::from(frame_w), usize::from(frame_h));
    let (left, top) = (usize::from(place.x), usize::from(place.y));
    let pixel = |x: usize, y: usize| -> [f32; 4] {
        let at = y
            .saturating_mul(src.width)
            .saturating_add(x)
            .saturating_mul(4);
        match src.data.get(at..at + 4) {
            Some(&[r, g, b, a]) => {
                let a = f32::from(a) / 255.0;
                [f32::from(r) * a, f32::from(g) * a, f32::from(b) * a, a]
            }
            _ => [0.0; 4],
        }
    };
    for dy in 0..dst_h {
        let sy = dest_to_source(dy, dst_h, src.height);
        // sy is clamped to [0, height - 1], so the cast cannot wrap.
        let y0 = sy.floor() as usize;
        let y1 = y0.saturating_add(1).min(src.height - 1);
        let fy = sy - y0 as f32;
        for dx in 0..dst_w {
            let sx = dest_to_source(dx, dst_w, src.width);
            let x0 = sx.floor() as usize;
            let x1 = x0.saturating_add(1).min(src.width - 1);
            let fx = sx - x0 as f32;
            let (p00, p10, p01, p11) = (pixel(x0, y0), pixel(x1, y0), pixel(x0, y1), pixel(x1, y1));
            let mut mixed = [0.0_f32; 4];
            for (channel, value) in mixed.iter_mut().enumerate() {
                let top = p00[channel] + (p10[channel] - p00[channel]) * fx;
                let bottom = p01[channel] + (p11[channel] - p01[channel]) * fx;
                *value = top + (bottom - top) * fy;
            }
            let alpha = mixed[3];
            if alpha <= 0.0 {
                continue;
            }
            let (x, y) = (left + dx, top + dy);
            if x >= frame_w || y >= frame_h {
                continue;
            }
            let at = (y * frame_w + x) * 3;
            if let Some(out) = rgb.get_mut(at..at + 3) {
                for (channel, value) in out.iter_mut().enumerate() {
                    let blended = mixed[channel] + f32::from(*value) * (1.0 - alpha);
                    // Clamped to a byte.
                    *value = blended.round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

/// Draws the menu's text objects, each in its own colour or the menu's text colour.
/// How much text is squeezed horizontally on a 16:9 menu, so it keeps its shape when the anamorphic picture
/// is stretched to 16:9 on the screen (16:9 pixels are 4/3 as wide as 4:3 pixels).
const WIDE_SQUEEZE: f32 = 0.75;

/// The horizontal scale of text on `menu`.
fn squeeze(menu: &Menu) -> f32 {
    if menu.widescreen { WIDE_SQUEEZE } else { 1.0 }
}

/// The transform that draws `laid` with the centre of its bounds at `center`: mirrored and turned by
/// `orientation`, then squeezed by `sx`.
fn oriented_pen(
    laid: &Layout,
    sx: f32,
    orientation: Orientation,
    scale: (f32, f32),
    center: (f32, f32),
) -> filmcraft_text::Xform {
    oriented_pen_of(laid.bounds, sx, orientation, scale, center)
}

/// [`oriented_pen`] for a block with `bounds` (a vertical text's pieces together).
fn oriented_pen_of(
    bounds: [f32; 4],
    sx: f32,
    orientation: Orientation,
    scale: (f32, f32),
    center: (f32, f32),
) -> filmcraft_text::Xform {
    let [x0, y0, x1, y1] = bounds;
    let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
    let [a, b, c, d] = orientation.matrix();
    // Scaled (Encore's horizontal / vertical scale) before it is turned, squeezed after.
    let (a, b, c, d) = (a * scale.0, b * scale.0, c * scale.1, d * scale.1);
    let (a, c) = (a * sx, c * sx);
    [
        a,
        b,
        c,
        d,
        center.0 - (a * cx + c * cy),
        center.1 - (b * cx + d * cy),
    ]
}

/// A text's coverage mask with its edge treated as `mode` asks (Encore's anti-aliasing list). DiscCraft's
/// rasterizer gives one exact coverage; the modes reshape it: none keeps whole pixels, strong fills edge pixels
/// more, sharp narrows the edge, smooth spreads it over one more pixel.
fn antialiased(mut mask: Mask, mode: TextAntialias) -> Mask {
    match mode {
        TextAntialias::Crisp => {}
        TextAntialias::None => {
            for value in &mut mask.a {
                *value = if *value >= 0.5 { 1.0 } else { 0.0 };
            }
        }
        TextAntialias::Strong => {
            for value in &mut mask.a {
                *value = value.clamp(0.0, 1.0).powf(0.6);
            }
        }
        TextAntialias::Sharp => {
            for value in &mut mask.a {
                *value = ((*value - 0.5) * 1.8 + 0.5).clamp(0.0, 1.0);
            }
        }
        TextAntialias::Smooth => {
            let (w, h) = (mask.w, mask.h);
            let source = mask.a.clone();
            let at = |x: usize, y: usize| {
                if x >= w || y >= h {
                    return 0.0;
                }
                y.checked_mul(w)
                    .and_then(|row| row.checked_add(x))
                    .and_then(|i| source.get(i))
                    .copied()
                    .unwrap_or(0.0)
            };
            for y in 0..h {
                for x in 0..w {
                    // The pixel itself counts half; its four neighbours share the other half.
                    let around = at(x.wrapping_sub(1), y)
                        + at(x.saturating_add(1), y)
                        + at(x, y.wrapping_sub(1))
                        + at(x, y.saturating_add(1));
                    let smoothed = at(x, y) * 0.5 + around * 0.125;
                    if let Some(slot) = y
                        .checked_mul(w)
                        .and_then(|row| row.checked_add(x))
                        .and_then(|i| mask.a.get_mut(i))
                    {
                        *slot = smoothed.clamp(0.0, 1.0);
                    }
                }
            }
        }
    }
    mask
}

/// How much smaller a superscript or subscript is set (InDesign's and Photoshop's usual 58.3 %).
const SCRIPT_SIZE: f32 = 0.583;
/// How far a superscript is raised or a subscript lowered, as a share of the text size (33.3 %).
const SCRIPT_POSITION: f32 = 0.333;

/// A text's horizontal and vertical scale as factors.
fn text_scale(format: &TextFormat) -> (f32, f32) {
    let factor = |percent: u16| f32::from(percent.clamp(MIN_TEXT_SCALE, MAX_TEXT_SCALE)) / 100.0;
    (
        factor(format.horizontal_scale),
        factor(format.vertical_scale),
    )
}

/// The drawn size of `laid`: scaled by `scale`, turned by `orientation`, then squeezed by `sx`.
fn oriented_size(
    laid: &Layout,
    sx: f32,
    orientation: Orientation,
    scale: (f32, f32),
) -> (f32, f32) {
    oriented_size_of(laid.bounds, sx, orientation, scale)
}

/// [`oriented_size`] for a block with `bounds`.
fn oriented_size_of(
    bounds: [f32; 4],
    sx: f32,
    orientation: Orientation,
    scale: (f32, f32),
) -> (f32, f32) {
    let [x0, y0, x1, y1] = bounds;
    let (w, h) = ((x1 - x0) * scale.0, (y1 - y0) * scale.1);
    if orientation.swaps_sides() {
        (h * sx, w)
    } else {
        (w * sx, h)
    }
}

/// The most texts, pictures and buttons of a menu that are drawn, each: several times what a menu can be given (64, 64
/// and 36). M6.995: the thousands a damaged project can list took minutes.
pub(crate) const MOST_ITEMS: usize = 256;

pub(crate) fn draw_texts(menu: &Menu, width: u16, height: u16, rgb: &mut [u8]) {
    if menu.texts.is_empty() {
        return;
    }
    let sx = squeeze(menu);
    let shown = menu.texts.iter().filter(|text| !text.hidden);
    for text in shown.take(MOST_ITEMS) {
        let family = family_for(text.font.as_deref());
        let Some((pieces, _, _, paints)) = text_layout(text, &family, sx) else {
            continue;
        };
        let (mask, mask_x, mask_y) = crate::text_block::rasterize_pieces(&pieces);
        let mask = antialiased(mask, text.format.antialias);
        if mask.w == 0 || mask.h == 0 {
            continue;
        }
        let color = text.color.unwrap_or(menu.text_color);
        let fills = paints.fills(
            &pieces,
            (&mask, mask_x, mask_y),
            color,
            text.format.antialias,
        );
        blend_shadow(
            &mask,
            mask_x,
            mask_y,
            text.shadow.as_ref(),
            rgb,
            width,
            height,
        );
        // Layer effects (M6.342), as an image's: the outer glow under the text, the rest over it.
        blend_effects(
            crate::effects::under(&mask, mask_x, mask_y, &text.effects),
            rgb,
            (width, height),
        );
        for (fill, x, y, color) in &fills {
            blend_mask(fill, *x, *y, *color, rgb, width, height);
        }
        blend_effects(
            crate::effects::over(&mask, mask_x, mask_y, &text.effects),
            rgb,
            (width, height),
        );
    }
}

/// Draws layer effects (each a coverage mask in its colour) over the frame.
fn blend_effects(
    painted: Vec<crate::effects::Painted>,
    rgb: &mut [u8],
    (width, height): (u16, u16),
) {
    for (effect, x, y, color) in painted {
        blend_mask(&effect, x, y, color, rgb, width, height);
    }
}

/// Draws `shadow` (when there is one) of an object whose coverage is `mask` at `mask_x`, `mask_y`.
fn blend_shadow(
    mask: &Mask,
    mask_x: i32,
    mask_y: i32,
    shadow: Option<&DropShadow>,
    rgb: &mut [u8],
    width: u16,
    height: u16,
) {
    if let Some(shadow) = shadow
        && let Some((shade, x, y)) = crate::shadow::shadow_mask(mask, mask_x, mask_y, shadow)
    {
        blend_mask(&shade, x, y, shadow.color, rgb, width, height);
    }
}

/// The frame rectangle a text object covers (at least its size square, also for an empty text).
pub(crate) fn text_rect(menu: &Menu, text: &MenuText) -> Rect {
    let size = text.size.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE);
    let family = family_for(text.font.as_deref());
    let sx = squeeze(menu);
    let (w, h) = match (
        text_layout(text, &family, sx),
        text.box_width,
        text.box_height,
    ) {
        (Some((_, (w, h), _, _)), _, _) => (to_side(w), to_side(h)),
        // An empty paragraph box (the last frames of a threaded text the text does not reach, M6.766): its box.
        (None, Some(w), Some(h)) if !text.vertical => (
            w.clamp(
                disccraft_project::MIN_TEXT_BOX,
                disccraft_project::MAX_TEXT_BOX,
            ),
            h.clamp(
                disccraft_project::MIN_TEXT_BOX,
                disccraft_project::MAX_TEXT_BOX,
            ),
        ),
        (None, _, _) => (size, size),
    };
    // A text standing up (turned on its side, or vertical) is at least its size wide.
    let (min_w, min_h) = if text.orientation.swaps_sides() != text.vertical {
        (size, size / 2)
    } else {
        (size / 2, size)
    };
    Rect {
        x: text.x,
        y: text.y,
        w: w.max(min_w),
        h: h.max(min_h),
    }
}

/// The frame rectangle a text object covers as it is drawn: its box ([`text_rect`]) turned by its free angle about
/// the box's centre (for selecting and outlining it).
pub(crate) fn text_bounds(menu: &Menu, text: &MenuText) -> Rect {
    disccraft_project::rotated_bounds(text_rect(menu, text), text.orientation.angle)
}

/// A measured length as a rectangle side (at least 1 pixel).
fn to_side(length: f32) -> u16 {
    if length.is_finite() && length > 0.0 {
        // Finite and positive; `as` saturates at u16::MAX.
        (length.ceil() as u16).max(1)
    } else {
        1
    }
}

/// The parts of a text drawn in colours of their own (M6.389: characters given a colour in the Character panel):
/// byte ranges of its (single) laid-out piece's string with their colours, and the colour of each of its
/// decorations that has one (parallel to the layout's underlines).
#[derive(Default)]
struct Paints {
    /// Byte ranges of the laid-out string and their colours.
    glyphs: Vec<(std::ops::Range<usize>, [u8; 3])>,
    /// The colour of each underline or strikethrough, `None`: the text's.
    decorations: Vec<Option<[u8; 3]>>,
    /// A vertical text's: the colour of each of its pieces, `None`: the text's.
    pieces: Vec<Option<[u8; 3]>>,
}

impl Paints {
    /// The colour of the character at byte `at` of the laid-out string (`None`: the text's).
    fn color_at(&self, at: usize) -> Option<[u8; 3]> {
        self.glyphs
            .iter()
            .find(|(range, _)| range.contains(&at))
            .map(|(_, color)| *color)
    }

    /// What is drawn in each colour: the whole mask in `color` when no character has a colour of its own, else
    /// the characters (and decorations) in the text's colour, then those in each other one, each rasterized from
    /// the single piece.
    fn fills(
        &self,
        pieces: &[crate::text_block::Piece],
        (mask, x, y): (&Mask, i32, i32),
        color: [u8; 3],
        antialias: TextAntialias,
    ) -> Vec<(Mask, i32, i32, [u8; 3])> {
        // A vertical text: its pieces by colour.
        if self.pieces.iter().any(Option::is_some) {
            let mut colors: Vec<Option<[u8; 3]>> = vec![None];
            for own in self.pieces.iter().flatten() {
                if !colors.contains(&Some(*own)) {
                    colors.push(Some(*own));
                }
            }
            return colors
                .into_iter()
                .filter_map(|wanted| {
                    let part: Vec<crate::text_block::Piece> = pieces
                        .iter()
                        .zip(self.pieces.iter().chain(std::iter::repeat(&None)))
                        .filter(|(_, own)| **own == wanted)
                        .map(|(piece, _)| piece.clone())
                        .collect();
                    let (fill, fx, fy) = crate::text_block::rasterize_pieces(&part);
                    let fill = antialiased(fill, antialias);
                    (fill.w > 0 && fill.h > 0).then_some((fill, fx, fy, wanted.unwrap_or(color)))
                })
                .collect();
        }
        let [(laid, xf)] = pieces else {
            return vec![(mask.clone(), x, y, color)];
        };
        if self.glyphs.is_empty() {
            return vec![(mask.clone(), x, y, color)];
        }
        let mut colors: Vec<Option<[u8; 3]>> = vec![None];
        for (_, own) in &self.glyphs {
            if !colors.contains(&Some(*own)) {
                colors.push(Some(*own));
            }
        }
        colors
            .into_iter()
            .filter_map(|wanted| {
                let mut part = (**laid).clone();
                part.glyphs
                    .retain(|glyph| self.color_at(glyph.cluster) == wanted);
                let kept: Vec<bool> = (0..part.underlines.len())
                    .map(|index| self.decorations.get(index).copied().flatten() == wanted)
                    .collect();
                let mut keep = kept.iter();
                part.underlines
                    .retain(|_| keep.next().copied().unwrap_or(wanted.is_none()));
                let mut keep = kept.iter();
                part.underline_runs
                    .retain(|_| keep.next().copied().unwrap_or(wanted.is_none()));
                if part.glyphs.is_empty() && part.underlines.is_empty() {
                    return None;
                }
                let (fill, fx, fy) = crate::text_block::rasterize(&part, xf);
                let fill = antialiased(fill, antialias);
                (fill.w > 0 && fill.h > 0).then_some((fill, fx, fy, wanted.unwrap_or(color)))
            })
            .collect()
    }
}

/// The family, size, face and format of characters in `span` of a text set in `family`, `size`, `face` and
/// `format` (M6.390: a vertical text's parts are laid out in them).
pub(crate) fn span_setting(
    family: &str,
    (size, face, format): (f32, Option<&str>, &TextFormat),
    span: &SpanStyle,
) -> (String, f32, Option<String>, TextFormat) {
    let family = span
        .font
        .as_deref()
        .map_or_else(|| family.to_owned(), |font| family_for(Some(font)));
    let size = span.size.map_or(size, |own| {
        f32::from(own.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE))
    });
    let face = span.font_style.clone().or_else(|| face.map(str::to_owned));
    let mut format = *format;
    format.bold = span.bold.unwrap_or(format.bold);
    format.italic = span.italic.unwrap_or(format.italic);
    format.underline = span.underline.unwrap_or(format.underline);
    format.strikethrough = span.strikethrough.unwrap_or(format.strikethrough);
    format.caps = span.caps.unwrap_or(format.caps);
    format.tracking = span.tracking.unwrap_or(format.tracking);
    format.baseline = span.baseline.unwrap_or(format.baseline);
    (family, size, face, format)
}

/// A text's spans as byte ranges of its text (M6.389).
fn byte_spans(text: &MenuText) -> Vec<(std::ops::Range<usize>, SpanStyle)> {
    let mut offsets: Vec<usize> = text.text.char_indices().map(|(at, _)| at).collect();
    offsets.push(text.text.len());
    let last = offsets.len().saturating_sub(1);
    text.spans
        .iter()
        // (No more than a text holds: a project file can have any number.)
        .take(disccraft_project::MAX_TEXT_SPANS)
        .filter_map(|span| {
            let start = *offsets.get((span.start as usize).min(last))?;
            let end = *offsets.get((span.end as usize).min(last))?;
            (start < end).then(|| (start..end, span.style.clone()))
        })
        .collect()
}

/// The parts of `spans` inside `range`, counted from its start.
fn spans_in(
    spans: &[(std::ops::Range<usize>, SpanStyle)],
    range: &std::ops::Range<usize>,
) -> Vec<(std::ops::Range<usize>, SpanStyle)> {
    spans
        .iter()
        .filter_map(|(span, style)| {
            let start = span.start.max(range.start);
            let end = span.end.min(range.end);
            (start < end).then(|| (start - range.start..end - range.start, style.clone()))
        })
        .collect()
}

/// `spans` (byte ranges of a text) moved onto the text's `lines` (byte ranges of it) laid one after another, each
/// after a line break.
fn spans_on_lines(
    spans: &[(std::ops::Range<usize>, SpanStyle)],
    lines: &[std::ops::Range<usize>],
) -> Vec<(std::ops::Range<usize>, SpanStyle)> {
    let mut moved = Vec::new();
    let mut at = 0_usize;
    for line in lines {
        moved.extend(
            spans_in(spans, line)
                .into_iter()
                .map(|(range, style)| (range.start + at..range.end + at, style)),
        );
        at = at.saturating_add(line.len()).saturating_add(1);
    }
    moved
}

/// The layout of a horizontal text whose characters have formatting of their own (M6.389): its lines wrapped with
/// each line measured as it is set, those past the box's height left out, and the colours of its characters.
/// (laid, overset, paints).
fn rich_layout(
    text: &MenuText,
    family: &str,
    (size, face, format): (f32, Option<&str>, &TextFormat),
    (limit, tall): (Option<f32>, Option<f32>),
) -> (Arc<Layout>, bool, Paints) {
    let spans = byte_spans(text);
    let source = text.text.as_str();
    let measure = |range: std::ops::Range<usize>| {
        let line = source.get(range.clone()).unwrap_or("");
        let laid = formatted_layout_spans(
            line,
            family,
            (size, face, format),
            (false, &[]),
            &spans_in(&spans, &range),
        )
        .0;
        let [x0, _, x1, _] = laid.bounds;
        x1 - x0
    };
    let rules = crate::wrap::Rules::of(format);
    let em = room_em(size, format);
    let (mut lines, mut room, ranges) = match (limit, format.align) {
        (Some(limit), disccraft_project::TextAlign::Justify) => {
            crate::wrap::justify_lines(source, limit, rules, &measure, em)
        }
        (limit, _) => {
            let ranges =
                crate::wrap::wrap_lines(source, limit.unwrap_or(f32::NAN), rules, &measure);
            (crate::wrap::joined(source, &ranges), Vec::new(), ranges)
        }
    };
    let laid_spans = spans_on_lines(&spans, &ranges);
    let mut overset = false;
    if let Some(tall) = tall {
        let high = |lines: &str| {
            let [_, y0, _, y1] = formatted_layout_spans(
                lines,
                family,
                (size, face, format),
                (false, &room),
                &laid_spans,
            )
            .0
            .bounds;
            y1 - y0
        };
        let kept = fitting_lines(&lines, tall, &high);
        if kept < lines.len() {
            overset = true;
            lines.truncate(kept);
            room.retain(|(range, _)| range.end <= kept);
        }
    }
    let (laid, runs) = formatted_layout_spans(
        &lines,
        family,
        (size, face, format),
        (false, &room),
        &laid_spans,
    );
    let glyphs: Vec<(std::ops::Range<usize>, [u8; 3])> = laid_spans
        .iter()
        .filter_map(|(range, style)| Some((range.clone(), style.color?)))
        .collect();
    let paints = Paints {
        decorations: laid
            .underline_runs
            .iter()
            .map(|run| {
                let start = runs.get(usize::from(*run).checked_sub(1)?)?.start;
                glyphs
                    .iter()
                    .find(|(range, _)| range.contains(&start))
                    .map(|(_, color)| *color)
            })
            .collect(),
        glyphs,
        pieces: Vec::new(),
    };
    (laid, overset, paints)
}

/// Lays out a text object: the pieces to draw (each a layout and its transform into the frame; one for a horizontal
/// text), the drawn size of its box, whose top-left corner is the text's x, y before a free turn (`sx`: the
/// horizontal squeeze the text is drawn with), whether lines are left out of its box, and the colours of its
/// characters that have their own.
#[allow(clippy::type_complexity)]
fn text_layout(
    text: &MenuText,
    family: &str,
    sx: f32,
) -> Option<(Vec<crate::text_block::Piece>, (f32, f32), bool, Paints)> {
    framed_text_layout(text, family, sx).map(|(laid, _)| laid)
}

/// Where a text is set in the frame (M6.398, for a type layer in a PSD): the transform from its block's space into
/// the frame, and the block's bounds in that space before its box widens them (a vertical text's columns).
struct Framing {
    pen: filmcraft_text::Xform,
    block: [f32; 4],
}

/// The most of a menu's text that is laid out, characters and lines: twice what `menu.addText` takes (1,000 characters,
/// but a PSD's text can be longer), and as many lines as a text is wrapped into.
const MOST_DRAWN: (usize, usize) = (2_000, 500);

/// The start of a menu's or a button's text that is laid out (M6.995: a damaged project's text of megabytes took
/// minutes and gigabytes of memory to draw).
fn drawn_part(text: &str) -> &str {
    crate::wrap::drawn_part(text, MOST_DRAWN.0, MOST_DRAWN.1)
}

/// `text` with the start of its text that is laid out ([`drawn_part`]).
fn drawn_text(text: &MenuText) -> std::borrow::Cow<'_, MenuText> {
    let part = drawn_part(&text.text);
    if part.len() == text.text.len() {
        return std::borrow::Cow::Borrowed(text);
    }
    std::borrow::Cow::Owned(MenuText {
        text: part.to_owned(),
        ..text.clone()
    })
}

/// [`text_layout`] with its [`Framing`].
#[allow(clippy::type_complexity)]
fn framed_text_layout(
    text: &MenuText,
    family: &str,
    sx: f32,
) -> Option<(
    (Vec<crate::text_block::Piece>, (f32, f32), bool, Paints),
    Framing,
)> {
    let text = &*drawn_text(text);
    if text.text.trim().is_empty() {
        return None;
    }
    let size = f32::from(text.size.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE));
    let format = text.format;
    let face = text.font_style.as_deref();
    let scale = text_scale(&format);
    // Paragraph text: the box's width (a vertical text's height) in the layout's own units, before the text is
    // scaled and squeezed.
    let limit = |along: f32| {
        text.box_width
            .map(|side| {
                f32::from(side.clamp(
                    disccraft_project::MIN_TEXT_BOX,
                    disccraft_project::MAX_TEXT_BOX,
                )) / along
            })
            .filter(|limit| limit.is_finite() && *limit > 0.0)
    };
    // The box's height (a vertical text's reach across its columns), in the layout's own units.
    let tall = |across: f32| {
        text.box_width
            .and(text.box_height)
            .map(|side| {
                f32::from(side.clamp(
                    disccraft_project::MIN_TEXT_BOX,
                    disccraft_project::MAX_TEXT_BOX,
                )) / across
            })
            .filter(|tall| tall.is_finite() && *tall > 0.0)
    };
    let mut overset = false;
    let mut paints = Paints::default();
    let em = room_em(size, &format);
    let (pieces, bounds, block) = if text.vertical {
        let rules = crate::wrap::Rules::of(&format);
        // Characters with formatting of their own (M6.389) are measured and set as they are.
        let spans = byte_spans(text);
        let source = text.text.as_str();
        let column_length = |range: std::ops::Range<usize>| {
            let line = source.get(range.clone()).unwrap_or("");
            let [_, y0, _, y1] = crate::text_block::vertical_block_spans(
                line,
                family,
                (size, face, &format),
                &[],
                &spans_in(&spans, &range),
            )
            .1;
            y1 - y0
        };
        let (mut columns, mut room, ranges) = match (limit(scale.1), format.align) {
            // Justified: each column but a paragraph's last spread down to the box.
            (Some(limit), disccraft_project::TextAlign::Justify) => {
                crate::wrap::justify_lines(source, limit, rules, &column_length, em)
            }
            (limit, _) => {
                let ranges = crate::wrap::wrap_lines(
                    source,
                    limit.unwrap_or(f32::NAN),
                    rules,
                    &column_length,
                );
                (crate::wrap::joined(source, &ranges), Vec::new(), ranges)
            }
        };
        let laid_spans = spans_on_lines(&spans, &ranges);
        // Columns past the box's reach are left out.
        if let Some(reach) = tall(scale.0 * sx) {
            let wide = |columns: &str| {
                let [x0, _, x1, _] =
                    crate::text_block::vertical_block(columns, family, size, face, &format).1;
                x1 - x0
            };
            let kept = fitting_lines(&columns, reach, &wide);
            if kept < columns.len() {
                overset = true;
                columns.truncate(kept);
                room.retain(|(range, _)| range.end <= kept);
            }
        }
        let (pieces, [x0, y0, x1, y1], colors) = crate::text_block::vertical_block_spans(
            &columns,
            family,
            (size, face, &format),
            &room,
            &laid_spans,
        );
        paints.pieces = colors;
        // The box keeps the size it was drawn, whatever the columns in it (as a horizontal box does): as long as
        // its columns may be, the columns placed in it by the alignment (top, middle, bottom), and as wide as its
        // reach, the columns from its right edge.
        let (top, bottom) = match limit(scale.1) {
            Some(limit) => {
                let spare = (limit - (y1 - y0)).max(0.0);
                let before = match format.align {
                    disccraft_project::TextAlign::Left | disccraft_project::TextAlign::Justify => {
                        0.0
                    }
                    disccraft_project::TextAlign::Center => spare * 0.5,
                    disccraft_project::TextAlign::Right => spare,
                };
                (y0 - before, y0 - before + limit.max(y1 - y0))
            }
            None => (y0, y1),
        };
        let left = tall(scale.0 * sx).map_or(x0, |reach| x1 - reach.max(x1 - x0));
        (pieces, [left, top, x1, bottom], [x0, y0, x1, y1])
    } else {
        let limit = limit(scale.0 * sx);
        let tall = tall(scale.1);
        let measure = |line: &str| {
            let [x0, _, x1, _] = formatted_layout(line, family, size, face, &format).bounds;
            x1 - x0
        };
        let rules = crate::wrap::Rules::of(&format);
        // Characters with formatting of their own (M6.389) are measured and set as they are.
        let rich = (!text.spans.is_empty())
            .then(|| rich_layout(text, family, (size, face, &format), (limit, tall)));
        let mut laid = match rich {
            Some((laid, cut, own)) => {
                overset = cut;
                paints = own;
                laid
            }
            None => {
                let (mut lines, mut room) = match (limit, format.align) {
                    // Justified: each line but a paragraph's last spread to the box.
                    (Some(limit), disccraft_project::TextAlign::Justify) => {
                        crate::wrap::justify(&text.text, limit, rules, &measure, em)
                    }
                    _ => (
                        limit.map_or_else(
                            || text.text.clone(),
                            |limit| crate::wrap::wrap(&text.text, limit, rules, &measure),
                        ),
                        Vec::new(),
                    ),
                };
                // Lines below the box's height are left out (Encore's overset text).
                if let Some(tall) = tall {
                    let high = |lines: &str| {
                        let [_, y0, _, y1] = formatted_layout_with(
                            lines,
                            family,
                            size,
                            face,
                            &format,
                            (false, &room),
                        )
                        .bounds;
                        y1 - y0
                    };
                    let kept = fitting_lines(&lines, tall, &high);
                    if kept < lines.len() {
                        overset = true;
                        lines.truncate(kept);
                        room.retain(|(range, _)| range.end <= kept);
                    }
                }
                formatted_layout_with(&lines, family, size, face, &format, (false, &room))
            }
        };
        // The box is as wide as it was drawn, whatever the lines in it: they are aligned inside it.
        if let Some(limit) = limit {
            let [x0, y0, x1, y1] = laid.bounds;
            let spare = (limit - (x1 - x0)).max(0.0);
            let before = match format.align {
                disccraft_project::TextAlign::Left | disccraft_project::TextAlign::Justify => 0.0,
                disccraft_project::TextAlign::Center => spare * 0.5,
                disccraft_project::TextAlign::Right => spare,
            };
            // As tall as its box when it has a height, whatever the lines in it.
            let bottom = tall.map_or(y1, |tall| y0 + tall);
            let mut owned = (*laid).clone();
            owned.bounds = [x0 - before, y0, x0 - before + limit.max(x1 - x0), bottom];
            laid = Arc::new(owned);
        }
        let bounds = laid.bounds;
        (vec![(laid, crate::text_block::IDENTITY)], bounds, bounds)
    };
    // The drawn (scaled, turned, squeezed) box starts at the text's x, y.
    let (w, h) = oriented_size_of(bounds, sx, text.orientation, scale);
    let center = (f32::from(text.x) + w * 0.5, f32::from(text.y) + h * 0.5);
    let pen = oriented_pen_of(bounds, sx, text.orientation, scale, center);
    let pieces: Vec<crate::text_block::Piece> = pieces
        .into_iter()
        .map(|(laid, xf)| (laid, crate::text_block::compose(&pen, &xf)))
        .collect();
    let finite = pieces
        .iter()
        .all(|(_, xf)| xf.iter().all(|value| value.is_finite()));
    (finite && w.is_finite() && h.is_finite())
        .then_some(((pieces, (w, h), overset, paints), Framing { pen, block }))
}

/// How much of `lines` (whole lines, a byte length) fits in `room`, by `extent` (the size of some lines): all of
/// it when it fits, else the most lines that do (none at all when even the first does not).
fn fitting_lines(lines: &str, room: f32, extent: &dyn Fn(&str) -> f32) -> usize {
    if extent(lines) <= room {
        return lines.len();
    }
    // The ends of the first 1, 2, … lines (not the last: all of them do not fit).
    let ends: Vec<usize> = lines.match_indices('\n').map(|(at, _)| at).collect();
    let (mut fits, mut over) = (0_usize, ends.len().saturating_add(1));
    while fits + 1 < over {
        let middle = fits + (over - fits) / 2;
        let end = ends.get(middle - 1).copied().unwrap_or(lines.len());
        if lines.get(..end).is_some_and(|head| extent(head) <= room) {
            fits = middle;
        } else {
            over = middle;
        }
    }
    match fits.checked_sub(1) {
        Some(last) => ends.get(last).copied().unwrap_or(0),
        None => 0,
    }
}

/// The em a justified line's room is counted in (as tracking is): the size the text is set in (smaller for
/// superscript and subscript).
pub(crate) fn room_em(size: f32, format: &TextFormat) -> f32 {
    if format.script == TextScript::Normal {
        size
    } else {
        size * SCRIPT_SIZE
    }
}

/// Whether a paragraph text has lines (columns) its box's height leaves out (Encore's overset text).
pub(crate) fn text_overset(menu: &Menu, text: &MenuText) -> bool {
    let family = family_for(text.font.as_deref());
    text_layout(text, &family, squeeze(menu)).is_some_and(|(_, _, overset, _)| overset)
}

/// Where the lines a horizontal paragraph text leaves out of its box start (M6.766, threaded text), in characters
/// of its text: the start of the first line that does not fit, wrapped as [`text_layout`] wraps and fits it.
/// `None` when every line fits, or for a text without a box's width and height or a vertical one.
pub(crate) fn text_flow_break(menu: &Menu, text: &MenuText) -> Option<usize> {
    let text = &*drawn_text(text);
    if text.vertical || text.text.trim().is_empty() {
        return None;
    }
    let (width, height) = (text.box_width?, text.box_height?);
    let family = family_for(text.font.as_deref());
    let sx = squeeze(menu);
    let size = f32::from(text.size.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE));
    let format = text.format;
    let face = text.font_style.as_deref();
    let scale = text_scale(&format);
    let side = |side: u16, along: f32| {
        let length = f32::from(side.clamp(
            disccraft_project::MIN_TEXT_BOX,
            disccraft_project::MAX_TEXT_BOX,
        )) / along;
        (length.is_finite() && length > 0.0).then_some(length)
    };
    let limit = side(width, scale.0 * sx)?;
    let tall = side(height, scale.1)?;
    let source = text.text.as_str();
    let spans = byte_spans(text);
    let rules = crate::wrap::Rules::of(&format);
    let em = room_em(size, &format);
    let measure = |range: std::ops::Range<usize>| {
        let line = source.get(range.clone()).unwrap_or("");
        let laid = if spans.is_empty() {
            formatted_layout(line, &family, size, face, &format)
        } else {
            formatted_layout_spans(
                line,
                &family,
                (size, face, &format),
                (false, &[]),
                &spans_in(&spans, &range),
            )
            .0
        };
        let [x0, _, x1, _] = laid.bounds;
        x1 - x0
    };
    let (lines, room, ranges) = if format.align == disccraft_project::TextAlign::Justify {
        crate::wrap::justify_lines(source, limit, rules, &measure, em)
    } else {
        let ranges = crate::wrap::wrap_lines(source, limit, rules, &measure);
        (crate::wrap::joined(source, &ranges), Vec::new(), ranges)
    };
    let laid_spans = spans_on_lines(&spans, &ranges);
    let high = |lines: &str| {
        let [_, y0, _, y1] = formatted_layout_spans(
            lines,
            &family,
            (size, face, &format),
            (false, &room),
            &laid_spans,
        )
        .0
        .bounds;
        y1 - y0
    };
    let kept = fitting_lines(&lines, tall, &high);
    if kept >= lines.len() {
        return None;
    }
    // `kept` ends the last whole line that fits (0: none does); the next line is the first left out.
    let shown = if kept == 0 {
        0
    } else {
        lines
            .get(..kept)
            .map_or(0, |head| head.matches('\n').count().saturating_add(1))
    };
    let start = ranges.get(shown)?.start;
    Some(source.get(..start).map_or(0, |head| head.chars().count()))
}

/// How much of an em (in 1/1000) tsume at 100 per cent takes off the room after a kana or a kanji: about the
/// blank a Japanese font leaves at the two sides of such a character.
const TSUME_BODY: f32 = 100.0;
/// The blank half of a full-width punctuation mark, 1/1000 em.
const PUNCTUATION_BLANK: f32 = 500.0;

/// A full-width punctuation mark whose blank half is at its right (it closes, or ends a clause).
fn closes(c: char) -> bool {
    matches!(
        c,
        '、' | '。' | '，' | '．' | '」' | '』' | '）' | '】' | '〕' | '｝' | '〉' | '》'
    )
}

/// A full-width bracket whose blank half is at its left (it opens).
fn opens(c: char) -> bool {
    matches!(c, '「' | '『' | '（' | '【' | '〔' | '｛' | '〈' | '《')
}

/// A kana, a kanji or a full-width form: a character set in a full square.
fn full_width(c: char) -> bool {
    matches!(
        u32::from(c),
        0x3041..=0x309F | 0x30A0..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xFF01..=0xFF60
    )
}

/// The blanks the font of `style` leaves at the left and the right of `c` (1/1000 em), measured from its glyph
/// (M6.345): from the origin to where its outline starts, and from where it ends to the advance. `None` when the
/// font has no glyph with an outline for it. Kept per font and character.
pub(crate) fn side_blanks(style: &TextStyle, c: char) -> Option<(f32, f32)> {
    type Key = (String, String, bool, char);
    static MEASURED: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<Key, Option<(f32, f32)>>>,
    > = std::sync::OnceLock::new();
    let cache = MEASURED.get_or_init(Default::default);
    let key = (
        style.family.clone(),
        style.style.clone(),
        style.faux_bold,
        c,
    );
    if let Some(found) = cache.lock().ok().and_then(|cache| cache.get(&key).copied()) {
        return found;
    }
    // At 1000 pixels an em, a pixel is 1/1000 em.
    let probe = TextStyle {
        size: 1000.0,
        tracking: 0.0,
        kerning: false,
        baseline_shift: 0.0,
        faux_italic: false,
        underline: false,
        strikethrough: false,
        caps: Caps::Normal,
        ..style.clone()
    };
    let laid = layout(&c.to_string(), &probe, &ParagraphStyle::default());
    let measured = (|| {
        let glyph = laid.glyphs.first()?;
        let line = laid.lines.first()?;
        let advance = line.carets.last()?.1 - line.carets.first()?.1;
        let (x0, _, x1, _) =
            filmcraft_text::render::glyph_path(glyph, &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]).bounds()?;
        (advance > 0.0).then(|| (x0.clamp(0.0, advance), (advance - x1).clamp(0.0, advance)))
    })();
    if let Ok(mut cache) = cache.lock()
        && cache.len() < MAX_MEASURED_GLYPHS
    {
        let _ = cache.insert(key, measured);
    }
    measured
}

/// The most glyphs [`side_blanks`] keeps measured.
const MAX_MEASURED_GLYPHS: usize = 20_000;

/// The characters of `text` that are set closer to what follows them, and by how much (1/1000 em), for
/// `format`'s tsume and mojikumi. Empty when neither asks for anything.
///
/// Mojikumi: a punctuation mark at half width gives up its blank half ([`PUNCTUATION_BLANK`]): a closing one the
/// room after it, an opening one the room after the character before it (none at the head of a line). Tsume:
/// its percentage of the blank of a full-width character: for a kana or kanji the blank after it and the blank
/// before the kana or kanji that follows; for a punctuation mark that mojikumi left at full width its blank side.
/// `blanks` measures them glyph by glyph (M6.345, [`side_blanks`]); without a measure (`None`) a kana or kanji
/// has [`TSUME_BODY`] and a punctuation mark [`PUNCTUATION_BLANK`], a Japanese font's usual ones.
pub(crate) fn japanese_spacing(
    text: &str,
    format: &TextFormat,
    blanks: &dyn Fn(char) -> Option<(f32, f32)>,
) -> Vec<(std::ops::Range<usize>, f32)> {
    use disccraft_project::TextMojikumi;
    let tsume = f32::from(format.tsume.min(disccraft_project::MAX_TSUME)) / 100.0;
    let (every, line_end) = match format.mojikumi {
        TextMojikumi::PunctuationHalf => (true, true),
        TextMojikumi::LineEndHalf => (false, true),
        TextMojikumi::None | TextMojikumi::LineEndFull | TextMojikumi::PunctuationFull => {
            (false, false)
        }
    };
    if tsume <= 0.0 && !line_end {
        return Vec::new();
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    // What each character gives up of the room after it.
    let mut less = vec![0.0_f32; chars.len()];
    for (at, (_, c)) in chars.iter().enumerate() {
        let next = chars.get(at + 1).map(|(_, next)| *next);
        let ends_line = next.is_none_or(|next| next == '\n');
        if closes(*c) {
            let half = every || (line_end && ends_line);
            if let Some(slot) = less.get_mut(at) {
                *slot = if half {
                    PUNCTUATION_BLANK
                } else {
                    blanks(*c).map_or(PUNCTUATION_BLANK, |(_, right)| right) * tsume
                };
            }
        } else if opens(*c) {
            // Its blank is before it: the character before gives the room up.
            let before = at
                .checked_sub(1)
                .filter(|before| chars.get(*before).is_some_and(|(_, c)| *c != '\n'));
            if let Some(slot) = before.and_then(|before| less.get_mut(before)) {
                *slot += if every {
                    PUNCTUATION_BLANK
                } else {
                    blanks(*c).map_or(PUNCTUATION_BLANK, |(left, _)| left) * tsume
                };
            }
        } else if full_width(*c)
            && let Some(slot) = less.get_mut(at)
        {
            // The blank after it, and the one before a kana or kanji that follows it on the line.
            let measured = blanks(*c).map(|(_, right)| {
                let following = next
                    .filter(|next| full_width(*next) && !closes(*next) && !opens(*next))
                    .and_then(blanks)
                    .map_or(0.0, |(left, _)| left);
                right + following
            });
            *slot += measured.unwrap_or(TSUME_BODY) * tsume;
        }
    }
    chars
        .iter()
        .zip(less)
        .filter(|(_, less)| *less > 0.0)
        .map(|((offset, c), less)| (*offset..offset + c.len_utf8(), less))
        .collect()
}

/// Lays out `text` at `size` in `family` (and `face`, a style of it) with the Character panel's `format`: faux bold
/// / italic, lines, caps, tracking, kerning, baseline shift, superscript / subscript (smaller and moved; the line
/// box stays the full size's), alignment and leading. Scales and anti-aliasing are applied when it is drawn.
fn formatted_layout(
    text: &str,
    family: &str,
    size: f32,
    face: Option<&str>,
    format: &TextFormat,
) -> Arc<Layout> {
    formatted_layout_in(text, family, size, face, format, false)
}

/// [`formatted_layout`], or with `vertical` as a column (characters one under the other, centred on x 0).
pub(crate) fn formatted_layout_in(
    text: &str,
    family: &str,
    size: f32,
    face: Option<&str>,
    format: &TextFormat,
    vertical: bool,
) -> Arc<Layout> {
    formatted_layout_with(text, family, size, face, format, (vertical, &[]))
}

/// [`formatted_layout_in`] with `room` put after some characters (byte ranges of `text`, 1/1000 em, as tracking
/// is): a justified paragraph text's lines.
pub(crate) fn formatted_layout_with(
    text: &str,
    family: &str,
    size: f32,
    face: Option<&str>,
    format: &TextFormat,
    (vertical, room): (bool, &[(std::ops::Range<usize>, f32)]),
) -> Arc<Layout> {
    formatted_layout_spans(text, family, (size, face, format), (vertical, room), &[]).0
}

/// [`formatted_layout_with`] with characters set in formatting of their own (`spans`: byte ranges of `text` and
/// what they set over `format`, M6.389). Also the byte range of each style run the layout was given (a glyph's or
/// a decoration's run `i + 1` is the `i`th).
#[allow(clippy::type_complexity)]
fn formatted_layout_spans(
    text: &str,
    family: &str,
    (size, face, format): (f32, Option<&str>, &TextFormat),
    (vertical, room): (bool, &[(std::ops::Range<usize>, f32)]),
    spans: &[(std::ops::Range<usize>, SpanStyle)],
) -> (Arc<Layout>, Vec<std::ops::Range<usize>>) {
    let mut style = text_style(family, size);
    if let Some(face) = face.map(str::trim).filter(|face| !face.is_empty()) {
        style.style = face.to_owned();
    }
    style.faux_bold = format.bold;
    style.faux_italic = format.italic;
    style.underline = format.underline;
    style.strikethrough = format.strikethrough;
    style.caps = match format.caps {
        disccraft_project::TextCaps::Normal => Caps::Normal,
        disccraft_project::TextCaps::All => Caps::All,
        disccraft_project::TextCaps::Small => Caps::Small,
    };
    // Encore's カーニング as a number (M6.344): with metric kerning off, the same change between every two
    // characters, on top of the tracking.
    let manual = if format.kerning {
        0.0
    } else {
        f32::from(format.manual_kerning)
    };
    style.tracking = f32::from(format.tracking) + manual;
    style.kerning = format.kerning;
    style.baseline_shift = f32::from(format.baseline);
    let script_shift = match format.script {
        TextScript::Normal => None,
        TextScript::Superscript => Some(size * SCRIPT_POSITION),
        TextScript::Subscript => Some(-size * SCRIPT_POSITION),
    };
    let full_style = script_shift.map(|_| style.clone());
    if let Some(shift) = script_shift {
        style.size = size * SCRIPT_SIZE;
        style.baseline_shift += shift;
    }
    let paragraph = ParagraphStyle {
        align: match format.align {
            disccraft_project::TextAlign::Left | disccraft_project::TextAlign::Justify => {
                filmcraft_text::Align::Left
            }
            disccraft_project::TextAlign::Center => filmcraft_text::Align::Center,
            disccraft_project::TextAlign::Right => filmcraft_text::Align::Right,
        },
        vertical,
        ..ParagraphStyle::default()
    };
    // Encore's 行送り: the baselines `pitch` apart, whatever the font's own line height (set per style below).
    let pitch = format.line_pitch_at(size);
    // Tsume and mojikumi: Japanese characters set closer than the font sets them (tsume by each glyph's own
    // blanks across a line, M6.345); a justified line's room spreads them again.
    let measure = |c: char| side_blanks(&style, c);
    let fixed = |_: char| None;
    let blanks: &dyn Fn(char) -> Option<(f32, f32)> = if vertical { &fixed } else { &measure };
    let mut spacing = japanese_spacing(text, format, blanks);
    for (range, more) in room {
        match spacing.iter_mut().find(|(at, _)| at.start == range.start) {
            Some((_, less)) => *less -= *more,
            None => spacing.push((range.clone(), -*more)),
        }
    }
    spacing.retain(|(_, less)| *less != 0.0);
    // A span's characters in the text's style with the span's fields over it.
    let own = |base: &TextStyle, span: &SpanStyle| {
        let mut set = base.clone();
        if let Some(font) = span.font.as_deref() {
            set.family = family_for(Some(font));
        }
        if let Some(face) = span
            .font_style
            .as_deref()
            .map(str::trim)
            .filter(|face| !face.is_empty())
        {
            set.style = face.to_owned();
        }
        if let Some(bold) = span.bold {
            set.faux_bold = bold;
        }
        if let Some(italic) = span.italic {
            set.faux_italic = italic;
        }
        if let Some(underline) = span.underline {
            set.underline = underline;
        }
        if let Some(strikethrough) = span.strikethrough {
            set.strikethrough = strikethrough;
        }
        if let Some(caps) = span.caps {
            set.caps = match caps {
                disccraft_project::TextCaps::Normal => Caps::Normal,
                disccraft_project::TextCaps::All => Caps::All,
                disccraft_project::TextCaps::Small => Caps::Small,
            };
        }
        if let Some(tracking) = span.tracking {
            set.tracking = f32::from(tracking) + manual;
        }
        // Its own size and baseline shift, made smaller and moved as the text's are for superscript / subscript.
        let own_size = span.size.map_or(size, |own| {
            f32::from(own.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE))
        });
        let own_shift = f32::from(span.baseline.unwrap_or(format.baseline));
        let scale = base.size / size.max(1.0);
        set.size = own_size * scale;
        set.baseline_shift = match format.script {
            TextScript::Normal => own_shift,
            TextScript::Superscript => own_shift + own_size * SCRIPT_POSITION,
            TextScript::Subscript => own_shift - own_size * SCRIPT_POSITION,
        };
        set
    };
    let lay = |style: &TextStyle| {
        let mut paragraph = paragraph.clone();
        // (A column of a vertical text is one line: its columns are placed by the caller.)
        if !vertical {
            paragraph.leading = pitch - own_line_height(style);
        }
        // The spans' characters in their own style, then each character set closer or spread (in its span's
        // style), which wins where they meet.
        let mut runs: Vec<StyleRun> = spans
            .iter()
            .map(|(range, span)| StyleRun {
                range: range.clone(),
                style: own(style, span),
            })
            .collect();
        runs.extend(spacing.iter().map(|(range, less)| {
            let mut tighter = spans
                .iter()
                .find(|(span, _)| span.contains(&range.start))
                .map_or_else(|| style.clone(), |(_, span)| own(style, span));
            tighter.tracking -= *less;
            StyleRun {
                range: range.clone(),
                style: tighter,
            }
        }));
        let own = match runs.as_slice() {
            [] => layout(text, style, &paragraph),
            runs => layout_rich(text, style, runs, &paragraph),
        };
        // M6.835: what the fonts lack, in a family that has it.
        let borrowed = crate::borrowed::runs(text, style, &runs, &own);
        let lent = borrowed.len();
        runs.extend(borrowed);
        let ranges = runs.iter().map(|run| run.range.clone()).collect();
        let laid = match lent {
            0 => own,
            lent => Arc::new(crate::borrowed::lay_out(
                text, style, &runs, lent, &paragraph,
            )),
        };
        (laid, ranges)
    };
    let (mut laid, runs) = lay(&style);
    if let (Some(full_style), Some(shift)) = (full_style, script_shift) {
        let full = lay(&full_style).0;
        let mut bounds = laid.bounds;
        // The moved small text and the full-size line boxes together.
        bounds[1] = (bounds[1] - shift).min(full.bounds[1]);
        bounds[3] = (bounds[3] - shift).max(full.bounds[3]);
        let mut owned = (*laid).clone();
        owned.bounds = bounds;
        laid = Arc::new(owned);
    }
    (laid, runs)
}

/// How far apart the layout puts two lines of `style` with no leading: the font's own line height.
fn own_line_height(style: &TextStyle) -> f32 {
    let probe = layout("X\nX", style, &ParagraphStyle::default());
    match (probe.lines.first(), probe.lines.get(1)) {
        (Some(first), Some(second)) => second.baseline - first.baseline,
        _ => style.size * disccraft_project::AUTO_LEADING,
    }
}

/// Stretches each picture over its button's video thumbnail area (Encore's `(%)` layer), clipped to the frame.
pub(crate) fn draw_thumbnails(
    menu: &Menu,
    width: u16,
    height: u16,
    rgb: &mut [u8],
    pictures: &[crate::ThumbnailPicture<'_>],
) {
    for picture in pictures {
        let Some(button) = menu
            .buttons
            .get(picture.button)
            .filter(|button| !button.hidden)
        else {
            continue;
        };
        let Some(area) = button.thumbnail_placed() else {
            continue;
        };
        if disccraft_project::normalized_angle(i32::from(button.orientation.angle)) != 0 {
            draw_turned_thumbnail(button, area, (width, height), rgb, picture);
            continue;
        }
        // Inside the frame only (a rectangle from a file may reach far outside it).
        let w = area.w.min(width.saturating_sub(area.x));
        let h = area.h.min(height.saturating_sub(area.y));
        if w == 0 || h == 0 {
            continue;
        }
        let mut scaled = vec![0u8; usize::from(w) * usize::from(h) * 3];
        if !scale_rgb_into(
            picture.rgb,
            picture.width,
            picture.height,
            w,
            h,
            &mut scaled,
        ) {
            continue;
        }
        let row_bytes = usize::from(w) * 3;
        for (row, line) in scaled.chunks_exact(row_bytes).enumerate() {
            let y = usize::from(area.y) + row;
            let start = (y * usize::from(width) + usize::from(area.x)) * 3;
            if let Some(target) = rgb.get_mut(start..start + row_bytes) {
                target.copy_from_slice(line);
            }
        }
    }
}

/// The largest side a turned video thumbnail is scaled to before it is turned.
const MAX_THUMBNAIL_SIDE: u16 = 4096;

/// A video thumbnail turned with its button's content: the picture scaled to the thumbnail's size, then each frame
/// pixel of the turned area's bounds takes the picture pixel it shows (nearest).
fn draw_turned_thumbnail(
    button: &Button,
    area: Rect,
    (width, height): (u16, u16),
    rgb: &mut [u8],
    picture: &crate::ThumbnailPicture<'_>,
) {
    let (w, h) = (
        area.w.min(MAX_THUMBNAIL_SIDE),
        area.h.min(MAX_THUMBNAIL_SIDE),
    );
    if w == 0 || h == 0 {
        return;
    }
    let mut scaled = vec![0u8; usize::from(w) * usize::from(h) * 3];
    if !scale_rgb_into(
        picture.rgb,
        picture.width,
        picture.height,
        w,
        h,
        &mut scaled,
    ) {
        return;
    }
    let pivot = button.content_centre();
    let angle = button.orientation.angle;
    let bounds = disccraft_project::rotated_bounds_about(area, pivot, angle);
    let back = -i32::from(angle);
    for y in bounds.y..bounds.y.saturating_add(bounds.h).min(height) {
        for x in bounds.x..bounds.x.saturating_add(bounds.w).min(width) {
            // The pixel centre turned back about the pivot, into the upright area.
            let (ux, uy) = turned_about(
                (f32::from(x) + 0.5, f32::from(y) + 0.5),
                pivot,
                disccraft_project::normalized_angle(back),
            );
            let (lx, ly) = (ux - f32::from(area.x), uy - f32::from(area.y));
            if lx < 0.0 || ly < 0.0 || lx >= f32::from(area.w) || ly >= f32::from(area.h) {
                continue;
            }
            // Inside the area; `as` truncates the non-negative position.
            let sx = ((lx / f32::from(area.w)) * f32::from(w)) as usize;
            let sy = ((ly / f32::from(area.h)) * f32::from(h)) as usize;
            let from = (sy * usize::from(w) + sx) * 3;
            let to = (usize::from(y) * usize::from(width) + usize::from(x)) * 3;
            if let (Some(source), Some(target)) = (
                scaled.get(from..from + 3).map(<[u8]>::to_vec),
                rgb.get_mut(to..to + 3),
            ) {
                target.copy_from_slice(&source);
            }
        }
    }
}

pub(crate) fn draw_labels(menu: &Menu, width: u16, height: u16, rgb: &mut [u8]) {
    let family = family_for(menu.label_font.as_deref());
    let color = menu.text_color;
    let sx = squeeze(menu);

    let shown = menu.buttons.iter().filter(|button| !button.hidden);
    for button in shown.take(MOST_ITEMS) {
        draw_label(button, &family, sx, color, width, height, rgb);
    }
}

/// Loads a background image. A vector drawing (SVG) is rendered at the frame size, so its edges stay sharp;
/// an 8-bit RGB PNG in sRGB is read directly; other images (JPEG, PSD, TIFF, a grey or 16-bit PNG, ...) go through
/// PhotoCraft.
pub(crate) fn load_image(
    project: &Project,
    asset: AssetId,
    width: u16,
    height: u16,
) -> Result<SourceImage, MenuError> {
    let asset = project
        .assets
        .get(&asset)
        .ok_or_else(|| MenuError::Invalid("background asset does not exist".to_string()))?;

    let path = Path::new(&asset.path);
    #[cfg(test)]
    crate::made_pictures::tests::count_a_file_read();
    let mut image = if let Some(image) = plain_png(path) {
        image
    } else {
        rgba_source(
            if disccraft_photo::is_svg(path) {
                disccraft_photo::render_svg_fill(path, u32::from(width), u32::from(height))
            } else {
                disccraft_photo::load_menu_background(path)
            }
            .map_err(|error| MenuError::Invalid(error.to_string()))?,
        )?
    };
    // Interpret Footage ▸ Ignore Alpha Channel: every pixel opaque.
    if asset.ignore_alpha && image.channels == 4 {
        for pixel in image.data.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
    }
    Ok(image)
}

/// Wraps a decoded RGBA image, checking its size.
fn rgba_source(image: disccraft_photo::Image8) -> Result<SourceImage, MenuError> {
    let width = usize::try_from(image.width)
        .map_err(|_| MenuError::Invalid("image width too large".to_string()))?;
    let height = usize::try_from(image.height)
        .map_err(|_| MenuError::Invalid("image height too large".to_string()))?;
    if width == 0 || height == 0 || width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return Err(MenuError::Invalid(
            "image dimensions out of range".to_string(),
        ));
    }
    let expected = width.checked_mul(height).and_then(|n| n.checked_mul(4));
    if expected != Some(image.rgba.len()) {
        return Err(MenuError::Invalid("image buffer size mismatch".to_string()));
    }
    Ok(SourceImage {
        data: image.rgba,
        width,
        height,
        channels: 4,
    })
}

/// The picture of a PNG file of 8-bit RGB or RGBA in sRGB; `None` for another file (M6.797: a PNG with a colour profile
/// of its own, and a grey or 16-bit one, which had been refused, so that a menu with one could not be drawn; M6.1049: one
/// stored turned or mirrored, which was drawn as it is stored).
fn plain_png(path: &Path) -> Option<SourceImage> {
    if !is_png(path)
        || disccraft_photo::own_still(path).is_some()
        || disccraft_photo::is_turned_png(path)
    {
        return None;
    }
    decode_png(path).ok()
}

fn is_png(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
}

/// A button's subpicture from a PNG, as a PSD's `(=1)` / `(=2)` / `(=3)` layers give it: its size and each pixel's
/// value, 0 (none) for a transparent pixel (alpha under half; with no alpha, black), else 1, 2 or 3 by how light it
/// is (dark, mid, light thirds), which the menu's colour set colours.
///
/// # Errors
///
/// When the PNG cannot be read.
pub fn subpicture_from_png(path: &Path) -> Result<(u32, u32, Vec<u8>), MenuError> {
    let image = match decode_png(path) {
        Ok(image) => image,
        // M6.797: a grey or 16-bit PNG, through PhotoCraft (which gives every picture an alpha: opaque all over, it is
        // a picture with none).
        Err(_) => {
            let mut image = rgba_source(
                disccraft_photo::load_menu_background(path)
                    .map_err(|error| MenuError::Invalid(error.to_string()))?,
            )?;
            if image.data.iter().skip(3).step_by(4).all(|a| *a == 255) {
                image.data = image
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|&[r, g, b, _]| [r, g, b])
                    .collect();
                image.channels = 3;
            }
            image
        }
    };
    let values = image
        .data
        .chunks_exact(image.channels)
        .map(|pixel| {
            let channel = |index: usize| u32::from(pixel.get(index).copied().unwrap_or(0));
            let luma = (299 * channel(0) + 587 * channel(1) + 114 * channel(2)) / 1000;
            let transparent = if image.channels == 4 {
                channel(3) < 128
            } else {
                luma < 43
            };
            match (transparent, luma) {
                (true, _) => 0,
                (false, 0..=84) => 1,
                (false, 85..=169) => 2,
                (false, _) => 3,
            }
        })
        .collect();
    let size = |value: usize| {
        u32::try_from(value).map_err(|_| MenuError::Invalid("png too large".to_string()))
    };
    Ok((size(image.width)?, size(image.height)?, values))
}

fn decode_png(path: &Path) -> Result<SourceImage, MenuError> {
    let png_err =
        |e: &dyn std::fmt::Display| MenuError::Invalid(format!("{}: {e}", path.display()));
    let file = File::open(path).map_err(|e| png_err(&e))?;
    let mut decoder = Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|e| png_err(&e))?;

    let (color_type, bit_depth) = reader.output_color_type();
    if bit_depth != BitDepth::Eight {
        return Err(MenuError::Invalid("png must be 8-bit".to_string()));
    }

    let channels = match color_type {
        ColorType::Rgb => 3,
        ColorType::Rgba => 4,
        _ => {
            return Err(MenuError::Invalid("unsupported png color type".to_string()));
        }
    };

    let info = reader.info();
    let width = usize::try_from(info.width)
        .map_err(|_| MenuError::Invalid("png width too large".to_string()))?;
    let height = usize::try_from(info.height)
        .map_err(|_| MenuError::Invalid("png height too large".to_string()))?;

    if width == 0 || height == 0 || width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION {
        return Err(MenuError::Invalid(
            "png dimensions out of range".to_string(),
        ));
    }

    let len = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(channels))
        .ok_or_else(|| MenuError::Invalid("png buffer too large".to_string()))?;

    let mut data = vec![0u8; len];
    reader.next_frame(&mut data).map_err(|e| png_err(&e))?;

    Ok(SourceImage {
        data,
        width,
        height,
        channels,
    })
}

/// `src` (composited onto black) scaled to fill `dst_w` x `dst_h` of `rgb`. M6.652: by the conversions' filter
/// (`disccraft_photo::taps`: made smaller, each pixel the average of the source pixels it covers; made larger, the
/// Lanczos kernel), not by sampling two by two, which made a large photo's fine detail alias on a menu.
fn scale_bilinear(src: &SourceImage, dst_w: u16, dst_h: u16, rgb: &mut [u8]) {
    let dst_w = usize::from(dst_w);
    let dst_h = usize::from(dst_h);
    if scale_filtered(src, (dst_w, dst_h), rgb).is_some() {
        return;
    }
    for dy in 0..dst_h {
        for dx in 0..dst_w {
            let color = bilinear_color(src, dx, dy, dst_w, dst_h);
            set_pixel(rgb, dst_w, dx, dy, color);
        }
    }
}

/// [`scale_bilinear`]'s filtered scaling, in two passes (across, then down); `None` when the sizes do not fit.
fn scale_filtered(src: &SourceImage, size: (usize, usize), rgb: &mut [u8]) -> Option<()> {
    scale_pixels(&src.data, (src.width, src.height, src.channels), size, rgb)
}

/// The source rows [`scale_pixels`] makes the output's width side by side.
const ROWS: usize = 8;

/// [`scale_filtered`] of the pixels `data` of a picture of `width` x `height`. A few rows at a time (M6.1012): each pixel was
/// looked up, laid over black and rounded again for every output pixel that takes a part of it.
fn scale_pixels(
    data: &[u8],
    (width, height, channels): (usize, usize, usize),
    (dst_w, dst_h): (usize, usize),
    rgb: &mut [u8],
) -> Option<()> {
    use disccraft_photo::taps::{Enlarge, ONE, axis_taps};
    if width == 0 || height == 0 || channels == 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }
    if rgb.len() < dst_w.checked_mul(dst_h)?.checked_mul(3)? {
        return None;
    }
    let columns = axis_taps(width, dst_w, Enlarge::Lanczos);
    let rows = axis_taps(height, dst_h, Enlarge::Lanczos);
    // Across: each source row to the output's width, in floating point (a menu is one picture).
    let mut across = vec![0f32; height.checked_mul(dst_w)?.checked_mul(3)?];
    let part = |weight: &i32| *weight as f32 / ONE as f32;
    let mut lines = vec![[[0f32; ROWS]; 3]; width];
    let mut sources = data.chunks(width.checked_mul(channels)?);
    for out in across.chunks_mut(dst_w * 3 * ROWS) {
        lines.fill([[0.0; ROWS]; 3]);
        for (row, source) in sources.by_ref().take(ROWS).enumerate() {
            for (pixel, source) in lines.iter_mut().zip(source.chunks_exact(channels)) {
                for (channel, value) in pixel.iter_mut().zip(over_black(source)) {
                    if let Some(place) = channel.get_mut(row) {
                        *place = f32::from(value);
                    }
                }
            }
        }
        for (x, taps) in columns.iter().enumerate() {
            let mut sum = [[0f32; ROWS]; 3];
            let pixels = lines.get(taps.first..).unwrap_or_default();
            for (pixel, weight) in pixels.iter().zip(&taps.weights) {
                let weight = part(weight);
                for (total, channel) in sum.as_flattened_mut().iter_mut().zip(pixel.as_flattened())
                {
                    *total += channel * weight;
                }
            }
            for (row, out) in out.chunks_exact_mut(dst_w * 3).enumerate() {
                let out = out.get_mut(x * 3..x * 3 + 3).unwrap_or_default();
                for (out, channel) in out.iter_mut().zip(&sum) {
                    *out = channel.get(row).copied().unwrap_or_default();
                }
            }
        }
    }
    let mut sums = vec![0f32; dst_w * 3];
    for (out, taps) in rgb.chunks_exact_mut(dst_w * 3).zip(&rows) {
        sums.fill(0.0);
        let lines = across.chunks_exact(dst_w * 3).skip(taps.first);
        for (line, weight) in lines.zip(&taps.weights) {
            let weight = part(weight);
            for (total, value) in sums.iter_mut().zip(line) {
                *total += value * weight;
            }
        }
        for (out, sum) in out.iter_mut().zip(&sums) {
            *out = to_u8(*sum);
        }
    }
    Some(())
}

fn bilinear_color(src: &SourceImage, dx: usize, dy: usize, dst_w: usize, dst_h: usize) -> [u8; 3] {
    let sx = dest_to_source(dx, dst_w, src.width);
    let sy = dest_to_source(dy, dst_h, src.height);

    // sx / sy are clamped to [0, len - 1], so the casts cannot wrap.
    let x0 = sx.floor() as usize;
    let y0 = sy.floor() as usize;
    let x1 = x0.saturating_add(1).min(src.width.saturating_sub(1));
    let y1 = y0.saturating_add(1).min(src.height.saturating_sub(1));

    let fx = sx - x0 as f32;
    let fy = sy - y0 as f32;

    let p00 = sample_pixel(src, x0, y0);
    let p10 = sample_pixel(src, x1, y0);
    let p01 = sample_pixel(src, x0, y1);
    let p11 = sample_pixel(src, x1, y1);

    let top = mix_pixel(p00, p10, fx);
    let bottom = mix_pixel(p01, p11, fx);
    mix_pixel(top, bottom, fy)
}

fn dest_to_source(dest: usize, dst_len: usize, src_len: usize) -> f32 {
    if dst_len == 0 || src_len == 0 {
        return 0.0;
    }

    let dest_f = dest as f32;
    let dst_f = dst_len as f32;
    let src_f = src_len as f32;
    let max = src_len.saturating_sub(1) as f32;

    let coord = (dest_f + 0.5) * src_f / dst_f - 0.5;
    coord.clamp(0.0, max)
}

fn sample_pixel(src: &SourceImage, x: usize, y: usize) -> [u8; 3] {
    if x >= src.width || y >= src.height {
        return [0, 0, 0];
    }

    let Some(row) = y.checked_mul(src.width) else {
        return [0, 0, 0];
    };
    let Some(pixel) = row.checked_add(x) else {
        return [0, 0, 0];
    };
    let Some(idx) = pixel.checked_mul(src.channels) else {
        return [0, 0, 0];
    };
    let Some(end) = idx.checked_add(src.channels) else {
        return [0, 0, 0];
    };
    let Some(data) = src.data.get(idx..end) else {
        return [0, 0, 0];
    };

    over_black(data)
}

/// A pixel of a picture (its channels, the fourth its opacity) over black.
fn over_black(pixel: &[u8]) -> [u8; 3] {
    let channel = |index: usize| pixel.get(index).copied();
    let colour = [0, 1, 2].map(|index| channel(index).unwrap_or(0));
    match channel(3) {
        None | Some(255) => colour,
        Some(opacity) => {
            let alpha = f32::from(opacity) / 255.0;
            colour.map(|value| to_u8(f32::from(value) * alpha))
        }
    }
}

fn mix_pixel(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let [ar, ag, ab] = a;
    let [br, bg, bb] = b;

    [
        to_u8(f32::from(ar) + (f32::from(br) - f32::from(ar)) * t),
        to_u8(f32::from(ag) + (f32::from(bg) - f32::from(ag)) * t),
        to_u8(f32::from(ab) + (f32::from(bb) - f32::from(ab)) * t),
    ]
}

fn to_u8(value: f32) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

fn set_pixel(rgb: &mut [u8], width: usize, x: usize, y: usize, color: [u8; 3]) {
    let Some(x_base) = x.checked_mul(3) else {
        return;
    };
    let Some(row) = y.checked_mul(width).and_then(|n| n.checked_mul(3)) else {
        return;
    };
    let Some(base) = row.checked_add(x_base) else {
        return;
    };
    let Some(end) = base.checked_add(3) else {
        return;
    };
    let Some([r, g, b]) = rgb.get_mut(base..end) else {
        return;
    };

    let [cr, cg, cb] = color;
    *r = cr;
    *g = cg;
    *b = cb;
}

/// Scales an RGB24 picture of any size into the frame (`out` is `width * height * 3` bytes). Returns false and
/// leaves `out` alone when the picture's size does not match its bytes or is too large.
pub(crate) fn scale_rgb_into(
    rgb: &[u8],
    picture_width: usize,
    picture_height: usize,
    width: u16,
    height: u16,
    out: &mut [u8],
) -> bool {
    let fits = picture_width > 0
        && picture_height > 0
        && picture_width <= MAX_IMAGE_DIMENSION
        && picture_height <= MAX_IMAGE_DIMENSION
        && picture_width
            .checked_mul(picture_height)
            .and_then(|n| n.checked_mul(3))
            == Some(rgb.len())
        && out.len() == usize::from(width) * usize::from(height) * 3;
    if !fits {
        return false;
    }
    // The picture is a whole menu screen already (a video frame letterboxed to 4:3 with its own pixel shape, as
    // `asset.frame` and the build give it), so it fills the frame.
    let size = (usize::from(width), usize::from(height));
    let _ = scale_pixels(rgb, (picture_width, picture_height, 3), size, out);
    true
}

fn fill_color(rgb: &mut [u8], color: [u8; 3]) {
    let [cr, cg, cb] = color;

    for chunk in rgb.as_chunks_mut::<3>().0 {
        *chunk = [cr, cg, cb];
    }
}

fn draw_label(
    button: &Button,
    family: &str,
    sx: f32,
    color: [u8; 3],
    width: u16,
    height: u16,
    rgb: &mut [u8],
) {
    let Some((laid, pen)) = label_layout(button, family, sx) else {
        return;
    };
    let (mask, mask_x, mask_y) = crate::text_block::rasterize(&laid, &pen);
    let mask = antialiased(mask, button.label_format.antialias);
    if mask.w == 0 || mask.h == 0 {
        return;
    }

    blend_shadow(
        &mask,
        mask_x,
        mask_y,
        button.shadow.as_ref(),
        rgb,
        width,
        height,
    );
    // Layer effects of the button's text (M6.342).
    blend_effects(
        crate::effects::under(&mask, mask_x, mask_y, &button.effects),
        rgb,
        (width, height),
    );
    blend_mask(&mask, mask_x, mask_y, color, rgb, width, height);
    blend_effects(
        crate::effects::over(&mask, mask_x, mask_y, &button.effects),
        rgb,
        (width, height),
    );
}

/// Lays out a button's text, centred in the button (in the part its video thumbnail leaves; `sx`: the horizontal
/// squeeze). `None` for an empty text.
fn label_layout(
    button: &Button,
    family: &str,
    sx: f32,
) -> Option<(Arc<Layout>, filmcraft_text::Xform)> {
    if button.label.is_empty() {
        return None;
    }
    // The button's text with its own Character formatting (sized by the button standing upright, then turned
    // with it).
    let laid = formatted_layout(
        drawn_part(&button.label),
        family,
        label_size(button),
        button.label_font_style.as_deref(),
        &button.label_format,
    );
    let pen = oriented_pen(
        &laid,
        sx,
        button.orientation,
        text_scale(&button.label_format),
        label_center(button),
    );
    pen.iter()
        .all(|value| value.is_finite())
        .then_some((laid, pen))
}

/// The size of a button's text: from the button standing upright.
fn label_size(button: &Button) -> f32 {
    let rect = button.label_rect();
    font_size(if button.orientation.swaps_sides() {
        Rect {
            w: rect.h,
            h: rect.w,
            ..rect
        }
    } else {
        rect
    })
}

/// A menu text as a type layer of a PSD (M6.398: Encore writes a menu's texts as editable type): the text, its
/// formatting and alignment, a paragraph text's box, and the transform that sets it where DiscCraft draws it.
/// `None` for an empty text.
pub(crate) fn text_type(menu: &Menu, text: &MenuText) -> Option<PsdText> {
    let family = family_for(text.font.as_deref());
    let ((pieces, _, _, _), framing) = framed_text_layout(text, &family, squeeze(menu))?;
    let size = f32::from(text.size.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE));
    let color = text.color.unwrap_or(menu.text_color);
    let face = text.font_style.as_deref();
    let style = psd_char_style(&family, (size, face, &text.format), color);
    let runs = byte_spans(text)
        .into_iter()
        .map(|(range, span)| {
            let (family, size, face, format) =
                span_setting(&family, (size, face, &text.format), &span);
            (
                range,
                psd_char_style(
                    &family,
                    (size, face.as_deref(), &format),
                    span.color.unwrap_or(color),
                ),
            )
        })
        .collect();
    let (origin, area) = if text.vertical {
        // The first (right) column, on its centre line, at its top, middle or bottom.
        let [_, y0, x1, y1] = framing.block;
        let y = match text.format.align {
            disccraft_project::TextAlign::Left | disccraft_project::TextAlign::Justify => y0,
            disccraft_project::TextAlign::Center => (y0 + y1) * 0.5,
            disccraft_project::TextAlign::Right => y1,
        };
        ((x1 - size * 0.5, y), None)
    } else {
        let (laid, _) = pieces.first()?;
        if text.box_width.is_some() {
            // Text space starts at the box's top left. Photoshop sets the first baseline the font's ascent below
            // it, so the box's top is put there above DiscCraft's first baseline.
            let [x0, y0, x1, y1] = laid.bounds;
            let top = laid
                .lines
                .first()
                .zip(font_ascent(&family, face, size))
                .map_or(y0, |(line, ascent)| line.baseline - ascent);
            // Room below the lines when the box has no height of its own, so that none is set out of it.
            let slack = if text.box_height.is_some() { 0.0 } else { size };
            ((x0, top), Some([0.0, 0.0, x1 - x0, y1 - top + slack]))
        } else {
            let line = laid.lines.first()?;
            ((anchor(line, text.format.align), line.baseline), None)
        }
    };
    Some(PsdText {
        text: text.text.clone(),
        style,
        runs,
        align: psd_align(text.format.align),
        vertical: text.vertical,
        area,
        transform: placed(&framing.pen, origin)?,
        antialias: psd_antialias(text.format.antialias),
        shadow: text.shadow.as_ref().map(psd_shadow),
    })
}

/// A button's text as a type layer of a PSD (M6.398), as [`text_type`]; `None` for no text.
pub(crate) fn label_type(menu: &Menu, button: &Button) -> Option<PsdText> {
    let family = family_for(menu.label_font.as_deref());
    let (laid, pen) = label_layout(button, &family, squeeze(menu))?;
    let line = laid.lines.first()?;
    let format = &button.label_format;
    Some(PsdText {
        text: button.label.clone(),
        style: psd_char_style(
            &family,
            (
                label_size(button),
                button.label_font_style.as_deref(),
                format,
            ),
            menu.text_color,
        ),
        runs: Vec::new(),
        align: psd_align(format.align),
        vertical: false,
        area: None,
        transform: placed(&pen, (anchor(line, format.align), line.baseline))?,
        antialias: psd_antialias(format.antialias),
        shadow: None,
    })
}

/// Where a line's alignment anchors point text: its left end, middle or right end.
fn anchor(line: &filmcraft_text::Line, align: disccraft_project::TextAlign) -> f32 {
    match align {
        disccraft_project::TextAlign::Left | disccraft_project::TextAlign::Justify => line.x,
        disccraft_project::TextAlign::Center => line.x + line.width * 0.5,
        disccraft_project::TextAlign::Right => line.x + line.width,
    }
}

/// `pen` after moving the origin to `origin`, in doubles; `None` when it is not finite.
fn placed(pen: &filmcraft_text::Xform, (x, y): (f32, f32)) -> Option<[f64; 6]> {
    let xf = crate::text_block::compose(pen, &[1.0, 0.0, 0.0, 1.0, x, y]);
    xf.iter()
        .all(|value| value.is_finite())
        .then(|| xf.map(f64::from))
}

fn psd_char_style(
    family: &str,
    (size, face, format): (f32, Option<&str>, &TextFormat),
    color: [u8; 3],
) -> PsdCharStyle {
    PsdCharStyle {
        family: family.to_owned(),
        style: face.map(str::to_owned),
        postscript: postscript_name(family, face),
        size,
        color,
        faux_bold: format.bold,
        faux_italic: format.italic,
        underline: format.underline,
        strikethrough: format.strikethrough,
        caps: match format.caps {
            TextCaps::Normal => PsdCaps::Normal,
            TextCaps::All => PsdCaps::All,
            TextCaps::Small => PsdCaps::Small,
        },
        script: match format.script {
            TextScript::Normal => PsdScript::Normal,
            TextScript::Superscript => PsdScript::Superscript,
            TextScript::Subscript => PsdScript::Subscript,
        },
        tracking: f32::from(format.tracking),
        baseline_shift: f32::from(format.baseline),
    }
}

/// The typographic ascent (the OS/2 table's) of the face of `family` DiscCraft draws in `face` at `size` pixels.
fn font_ascent(family: &str, face: Option<&str>, size: f32) -> Option<f32> {
    use skrifa::raw::TableProvider;
    let _ = families::all();
    let resolved = filmcraft_text::resolve(family, face.unwrap_or("Regular"));
    if resolved.missing {
        return None;
    }
    let face = filmcraft_text::fonts::face(resolved.face);
    let font = face.font()?;
    let units = f32::from(font.head().ok()?.units_per_em());
    let ascent = f32::from(font.os2().ok()?.s_typo_ascender()) / units * size;
    (ascent.is_finite() && ascent > 0.0).then_some(ascent)
}

/// The PostScript name of the face of `family` DiscCraft draws in `face` (its regular one for `None`), as its
/// name table gives it; `None` when the family is not on this computer.
fn postscript_name(family: &str, face: Option<&str>) -> Option<String> {
    use skrifa::MetadataProvider;
    let _ = families::all();
    let resolved = filmcraft_text::resolve(family, face.unwrap_or("Regular"));
    if resolved.missing {
        return None;
    }
    let face = filmcraft_text::fonts::face(resolved.face);
    let font = face.font()?;
    let name = font
        .localized_strings(skrifa::string::StringId::POSTSCRIPT_NAME)
        .english_or_first()?
        .to_string();
    (!name.trim().is_empty()).then_some(name)
}

fn psd_align(align: disccraft_project::TextAlign) -> PsdTextAlign {
    match align {
        disccraft_project::TextAlign::Left => PsdTextAlign::Left,
        disccraft_project::TextAlign::Center => PsdTextAlign::Center,
        disccraft_project::TextAlign::Right => PsdTextAlign::Right,
        disccraft_project::TextAlign::Justify => PsdTextAlign::Justify,
    }
}

fn psd_antialias(mode: TextAntialias) -> PsdAntialias {
    match mode {
        TextAntialias::None => PsdAntialias::None,
        TextAntialias::Crisp => PsdAntialias::Crisp,
        TextAntialias::Strong => PsdAntialias::Strong,
        TextAntialias::Smooth => PsdAntialias::Smooth,
        TextAntialias::Sharp => PsdAntialias::Sharp,
    }
}

fn psd_shadow(shadow: &DropShadow) -> PsdShadow {
    PsdShadow {
        color: shadow.color,
        opacity: f32::from(shadow.opacity.min(100)) / 100.0,
        angle: f32::from(shadow.angle),
        distance: f32::from(shadow.distance),
        size: f32::from(shadow.size),
        spread: f32::from(shadow.spread.min(100)) / 100.0,
    }
}

/// Where the middle of a button's text is drawn: the middle of its part of the content box, moved by its offset,
/// then turned with the content about the content box's centre.
fn label_center(button: &Button) -> (f32, f32) {
    let rect = button.label_rect();
    let upright = (
        f32::from(rect.x) + f32::from(rect.w) * 0.5 + f32::from(button.label_offset[0]),
        f32::from(rect.y) + f32::from(rect.h) * 0.5 + f32::from(button.label_offset[1]),
    );
    turned_about(upright, button.content_centre(), button.orientation.angle)
}

/// `point` turned by `angle` (tenths of a degree, clockwise on screen) about `pivot`.
pub(crate) fn turned_about(point: (f32, f32), pivot: (f32, f32), angle: i16) -> (f32, f32) {
    if disccraft_project::normalized_angle(i32::from(angle)) == 0 {
        return point;
    }
    let (sin, cos) = (f32::from(angle) / 10.0).to_radians().sin_cos();
    let (dx, dy) = (point.0 - pivot.0, point.1 - pivot.1);
    (pivot.0 + dx * cos - dy * sin, pivot.1 + dx * sin + dy * cos)
}

/// The middle and the drawn size of a button's text (as [`label_layout`] draws it); `None` for no text.
fn label_extent(menu: &Menu, button: &Button) -> Option<((f32, f32), (f32, f32))> {
    if button.label.is_empty() {
        return None;
    }
    let family = family_for(menu.label_font.as_deref());
    let rect = button.label_rect();
    let upright = if button.orientation.swaps_sides() {
        Rect {
            w: rect.h,
            h: rect.w,
            ..rect
        }
    } else {
        rect
    };
    let laid = formatted_layout(
        drawn_part(&button.label),
        &family,
        font_size(upright),
        button.label_font_style.as_deref(),
        &button.label_format,
    );
    let size = oriented_size(
        &laid,
        squeeze(menu),
        button.orientation,
        text_scale(&button.label_format),
    );
    (size.0.is_finite() && size.1.is_finite()).then_some((label_center(button), size))
}

/// The frame rectangle a button's text covers where it is drawn (with its offset, turned with the content);
/// `None` for no text.
pub(crate) fn label_bounds(menu: &Menu, button: &Button) -> Option<Rect> {
    let ((cx, cy), (w, h)) = label_extent(menu, button)?;
    let x0 = (cx - w * 0.5).floor().max(0.0);
    let y0 = (cy - h * 0.5).floor().max(0.0);
    // Finite and clamped at 0; `as` saturates at u16::MAX.
    let upright = Rect {
        x: x0 as u16,
        y: y0 as u16,
        w: to_side(w),
        h: to_side(h),
    };
    Some(disccraft_project::rotated_bounds(
        upright,
        button.orientation.angle,
    ))
}

/// The frame rectangle a button's content covers as it is drawn: its content box, its text and its video
/// thumbnail, each where it is (moved, and turned with the content about the content box's centre), kept inside
/// the frame. Encore's bounds of a button set; the button's rectangle when the content was moved out or turned.
pub(crate) fn button_extent(menu: &Menu, button: &Button, frame: (u16, u16)) -> Rect {
    let pivot = button.content_centre();
    let angle = button.orientation.angle;
    let mut parts = vec![disccraft_project::rotated_bounds(
        button.content_box(),
        angle,
    )];
    parts.extend(label_bounds(menu, button));
    parts.extend(
        button
            .thumbnail_placed()
            .map(|area| disccraft_project::rotated_bounds_about(area, pivot, angle)),
    );
    // A subpicture that reaches past the content box (a pasted layer, M6.329) widens the button.
    parts.extend(
        button
            .subpicture
            .as_ref()
            .filter(|sub| sub.area.is_some())
            .map(|sub| {
                disccraft_project::rotated_bounds_about(
                    sub.rect_in(button.content_box()),
                    pivot,
                    angle,
                )
            }),
    );
    let x0 = parts.iter().map(|r| u32::from(r.x)).min().unwrap_or(0);
    let y0 = parts.iter().map(|r| u32::from(r.y)).min().unwrap_or(0);
    let x1 = parts
        .iter()
        .map(|r| u32::from(r.x) + u32::from(r.w))
        .max()
        .unwrap_or(1)
        .min(u32::from(frame.0));
    let y1 = parts
        .iter()
        .map(|r| u32::from(r.y) + u32::from(r.h))
        .max()
        .unwrap_or(1)
        .min(u32::from(frame.1));
    let side = |from: u32, to: u32| u16::try_from(to.saturating_sub(from).max(1)).unwrap_or(1);
    Rect {
        x: u16::try_from(x0).unwrap_or(0),
        y: u16::try_from(y0).unwrap_or(0),
        w: side(x0, x1),
        h: side(y0, y1),
    }
}

/// What Encore's Create Subpicture makes of a button that has no artwork in a PSD (M6.330): its content as it is
/// drawn before it is turned — the text where it covers a pixel by half or more, and the video thumbnail — over the
/// smallest frame rectangle holding them and its content box (the text may be moved out of the box). `None` when
/// the button shows neither.
pub(crate) fn own_subpicture(menu: &Menu, button: &Button) -> Option<(Rect, Vec<u8>)> {
    // Upright: the subpicture turns with the content when it is drawn (a mirror stays, as the text has it).
    let mut upright = button.clone();
    upright.orientation.angle = 0;
    let content = upright.content_box();
    let text = label_mask(menu, &upright);
    let thumbnail = upright.thumbnail_placed();
    if text.is_none() && thumbnail.is_none() {
        return None;
    }
    // The area: the content box, the text's mask and the thumbnail, inside the frame's coordinates.
    let mut x0 = i64::from(content.x);
    let mut y0 = i64::from(content.y);
    let mut x1 = x0 + i64::from(content.w);
    let mut y1 = y0 + i64::from(content.h);
    if let Some((mask, mx, my)) = &text {
        x0 = x0.min(i64::from(*mx));
        y0 = y0.min(i64::from(*my));
        x1 = x1.max(i64::from(*mx) + i64::try_from(mask.w).ok()?);
        y1 = y1.max(i64::from(*my) + i64::try_from(mask.h).ok()?);
    }
    if let Some(area) = thumbnail {
        x0 = x0.min(i64::from(area.x));
        y0 = y0.min(i64::from(area.y));
        x1 = x1.max(i64::from(area.x) + i64::from(area.w));
        y1 = y1.max(i64::from(area.y) + i64::from(area.h));
    }
    // No frame reaches past the last (M6.995).
    let last = i64::from(disccraft_project::MAX_RECT_SIDE);
    let (x0, y0) = (x0.clamp(0, last - 1), y0.clamp(0, last - 1));
    let (x1, y1) = (x1.clamp(x0 + 1, last), y1.clamp(y0 + 1, last));
    let rect = Rect {
        x: u16::try_from(x0).ok()?,
        y: u16::try_from(y0).ok()?,
        w: u16::try_from(x1 - x0).ok()?,
        h: u16::try_from(y1 - y0).ok()?,
    };
    let (w, h) = (usize::from(rect.w), usize::from(rect.h));
    let mut values = vec![0_u8; w.checked_mul(h)?];
    let mut set = |fx: i64, fy: i64| {
        let (Ok(col), Ok(row)) = (usize::try_from(fx - x0), usize::try_from(fy - y0)) else {
            return;
        };
        if col < w
            && let Some(value) = values.get_mut(row * w + col)
        {
            *value = 1;
        }
    };
    if let Some((mask, mx, my)) = &text {
        for row in 0..mask.h {
            for col in 0..mask.w {
                if mask
                    .a
                    .get(row * mask.w + col)
                    .is_some_and(|cover| *cover >= 0.5)
                {
                    set(
                        i64::from(*mx) + i64::try_from(col).ok()?,
                        i64::from(*my) + i64::try_from(row).ok()?,
                    );
                }
            }
        }
    }
    if let Some(area) = thumbnail {
        for fy in i64::from(area.y)..i64::from(area.y) + i64::from(area.h) {
            for fx in i64::from(area.x)..i64::from(area.x) + i64::from(area.w) {
                set(fx, fy);
            }
        }
    }
    values
        .iter()
        .any(|value| *value != 0)
        .then_some((rect, values))
}

/// A button's text as a coverage mask in frame pixels (for a text subpicture), with where its corner lands.
pub(crate) fn label_mask(menu: &Menu, button: &Button) -> Option<(Mask, i32, i32)> {
    let family = family_for(menu.label_font.as_deref());
    let sx = squeeze(menu);
    let (laid, pen) = label_layout(button, &family, sx)?;
    let (mask, x, y) = crate::text_block::rasterize(&laid, &pen);
    let mask = antialiased(mask, button.label_format.antialias);
    (mask.w > 0 && mask.h > 0).then_some((mask, x, y))
}

/// A transparent RGBA canvas with one menu text object drawn in its colour.
pub(crate) fn text_rgba(menu: &Menu, text: &MenuText, width: u16, height: u16) -> Vec<u8> {
    let mut rgba = vec![0u8; usize::from(width) * usize::from(height) * 4];
    let family = family_for(text.font.as_deref());
    let sx = squeeze(menu);
    if let Some((pieces, _, _, paints)) = text_layout(text, &family, sx) {
        let (mask, mask_x, mask_y) = crate::text_block::rasterize_pieces(&pieces);
        let mask = antialiased(mask, text.format.antialias);
        let color = text.color.unwrap_or(menu.text_color);
        let fills = paints.fills(
            &pieces,
            (&mask, mask_x, mask_y),
            color,
            text.format.antialias,
        );
        if let Some(shadow) = &text.shadow
            && let Some((shade, sx2, sy2)) =
                crate::shadow::shadow_mask(&mask, mask_x, mask_y, shadow)
        {
            mask_into_rgba(&shade, sx2, sy2, shadow.color, width, height, &mut rgba);
        }
        let under = crate::effects::under(&mask, mask_x, mask_y, &text.effects);
        let over = crate::effects::over(&mask, mask_x, mask_y, &text.effects);
        if under.is_empty() && over.is_empty() && fills.len() == 1 {
            mask_into_rgba(&mask, mask_x, mask_y, color, width, height, &mut rgba);
        } else {
            // With layer effects (M6.342), or characters in colours of their own (M6.389), each is laid over what
            // is below it.
            for (effect, ex, ey, effect_color) in under {
                mask_over_rgba(&effect, (ex, ey), effect_color, (width, height), &mut rgba);
            }
            for (fill, x, y, color) in &fills {
                mask_over_rgba(fill, (*x, *y), *color, (width, height), &mut rgba);
            }
            for (effect, ex, ey, effect_color) in over {
                mask_over_rgba(&effect, (ex, ey), effect_color, (width, height), &mut rgba);
            }
        }
    }
    rgba
}

/// M6.835: the characters of the menu's texts and of its buttons' that no font of this computer has, each once.
pub(crate) fn characters_without_a_font(menu: &Menu) -> Vec<char> {
    // The family and the face are all that decides which characters a style has.
    let set = |style: &mut TextStyle, family: Option<&str>, face: Option<&str>| {
        if let Some(family) = family {
            style.family = family_for(Some(family));
        }
        if let Some(face) = face.map(str::trim).filter(|face| !face.is_empty()) {
            style.style = face.to_owned();
        }
    };
    let plain = text_style(&family_for(None), MIN_TEXT_SIZE.into());
    let texts = menu.texts.iter().filter(|text| !text.hidden).map(|text| {
        let text = &*drawn_text(text);
        let mut style = plain.clone();
        set(&mut style, text.font.as_deref(), text.font_style.as_deref());
        let runs: Vec<StyleRun> = byte_spans(text)
            .into_iter()
            .map(|(range, span)| {
                let mut own = style.clone();
                set(&mut own, span.font.as_deref(), span.font_style.as_deref());
                StyleRun { range, style: own }
            })
            .collect();
        crate::borrowed::missing(&text.text, &style, &runs)
    });
    let labels = menu
        .buttons
        .iter()
        .filter(|button| !button.hidden)
        .map(|button| {
            let mut style = plain.clone();
            let face = button.label_font_style.as_deref();
            set(&mut style, menu.label_font.as_deref(), face);
            crate::borrowed::missing(drawn_part(&button.label), &style, &[])
        });
    let mut found = Vec::new();
    for character in texts.chain(labels).flatten() {
        if !found.contains(&character) {
            found.push(character);
        }
    }
    found
}

/// A transparent RGBA canvas with a button's text drawn in the menu's text colour.
pub(crate) fn label_rgba(menu: &Menu, button: &Button, width: u16, height: u16) -> Vec<u8> {
    let mut rgba = vec![0u8; usize::from(width) * usize::from(height) * 4];
    let family = family_for(menu.label_font.as_deref());
    let sx = squeeze(menu);
    if let Some((laid, pen)) = label_layout(button, &family, sx) {
        let (mask, mask_x, mask_y) = crate::text_block::rasterize(&laid, &pen);
        let mask = antialiased(mask, button.label_format.antialias);
        mask_into_rgba(
            &mask,
            mask_x,
            mask_y,
            menu.text_color,
            width,
            height,
            &mut rgba,
        );
    }
    rgba
}

/// Lays a coverage mask over an RGBA canvas as `color` (straight alpha, source over), as one layer of a text over
/// another (its layer effects, M6.342).
fn mask_over_rgba(
    mask: &Mask,
    (mask_x, mask_y): (i32, i32),
    color: [u8; 3],
    (width, height): (u16, u16),
    rgba: &mut [u8],
) {
    let (width, height) = (i64::from(width), i64::from(height));
    for (index, coverage) in mask.a.iter().enumerate() {
        let top = u32::from(to_u8(coverage.clamp(0.0, 1.0) * 255.0));
        if top == 0 || mask.w == 0 {
            continue;
        }
        let (Ok(col), Ok(row)) = (i64::try_from(index % mask.w), i64::try_from(index / mask.w))
        else {
            continue;
        };
        let x = i64::from(mask_x).saturating_add(col);
        let y = i64::from(mask_y).saturating_add(row);
        if x < 0 || y < 0 || x >= width || y >= height {
            continue;
        }
        let Some(at) = y
            .checked_mul(width)
            .and_then(|n| n.checked_add(x))
            .and_then(|n| usize::try_from(n).ok())
            .and_then(|n| n.checked_mul(4))
        else {
            continue;
        };
        let Some(pixel) = rgba.get_mut(at..at + 4) else {
            continue;
        };
        let under = u32::from(pixel[3]);
        // Both alphas times 255.
        let alpha = top * 255 + under * (255 - top);
        for (channel, value) in pixel.iter_mut().take(3).zip(color) {
            let mixed = u32::from(value) * top * 255 + u32::from(*channel) * under * (255 - top);
            *channel = u8::try_from((mixed + alpha / 2) / alpha.max(1)).unwrap_or(u8::MAX);
        }
        pixel[3] = u8::try_from((alpha + 127) / 255).unwrap_or(u8::MAX);
    }
}

/// Writes a coverage mask into an RGBA canvas as `color` with the coverage as alpha (the larger alpha wins).
fn mask_into_rgba(
    mask: &Mask,
    mask_x: i32,
    mask_y: i32,
    color: [u8; 3],
    width: u16,
    height: u16,
    rgba: &mut [u8],
) {
    let width = i64::from(width);
    let height = i64::from(height);
    for row in 0..mask.h {
        for col in 0..mask.w {
            let Some(coverage) = row
                .checked_mul(mask.w)
                .and_then(|n| n.checked_add(col))
                .and_then(|index| mask.a.get(index))
            else {
                continue;
            };
            let alpha = to_u8(coverage.clamp(0.0, 1.0) * 255.0);
            if alpha == 0 {
                continue;
            }
            let (Ok(col), Ok(row)) = (i64::try_from(col), i64::try_from(row)) else {
                continue;
            };
            let x = i64::from(mask_x).saturating_add(col);
            let y = i64::from(mask_y).saturating_add(row);
            if x < 0 || y < 0 || x >= width || y >= height {
                continue;
            }
            let Some(index) = y
                .checked_mul(width)
                .and_then(|n| n.checked_add(x))
                .and_then(|n| usize::try_from(n).ok())
                .and_then(|n| n.checked_mul(4))
            else {
                continue;
            };
            if let Some(pixel) = rgba.get_mut(index..index + 4)
                && pixel.get(3).is_some_and(|old| *old < alpha)
            {
                pixel.copy_from_slice(&[color[0], color[1], color[2], alpha]);
            }
        }
    }
}

fn font_size(rect: Rect) -> f32 {
    // (A button is no higher than the largest frame, whatever a damaged project says.)
    let size = f32::from(rect.h.min(1080)) * 0.5;
    if size.is_finite() && size >= 12.0 {
        size
    } else {
        12.0
    }
}

fn text_style(family: &str, size: f32) -> TextStyle {
    TextStyle {
        family: family.to_string(),
        style: String::from("Regular"),
        size,
        tracking: 0.0,
        kerning: true,
        ligatures: true,
        baseline_shift: 0.0,
        faux_bold: false,
        faux_italic: false,
        caps: Caps::Normal,
        underline: false,
        strikethrough: false,
    }
}

/// The family to draw with: `requested` when this computer has it, otherwise the default Japanese font.
/// The font family a text without one of its own is set in (M6.507: a disc label's, in DesignCraft too).
pub(crate) fn default_family() -> String {
    family_for(None)
}

fn family_for(requested: Option<&str>) -> String {
    let requested = requested.map(str::trim).filter(|name| !name.is_empty());
    requested
        .filter(|family| families::has(family))
        .unwrap_or_else(|| families::own())
        .to_owned()
}

/// The font families on this computer, by name (for a font list in an editor).
pub(crate) fn font_families() -> Vec<String> {
    families::all()
        .iter()
        .map(|(family, _)| family.clone())
        .collect()
}

/// The styles of a family (the default font's when `requested` is `None` or not on this computer), lightest first.
pub(crate) fn font_styles(requested: Option<&str>) -> Vec<String> {
    let family = family_for(requested);
    let found = families::all().iter().find(|(name, _)| *name == family);
    found.map(|(_, styles)| styles.clone()).unwrap_or_default()
}

fn blend_mask(
    mask: &Mask,
    mask_x: i32,
    mask_y: i32,
    color: [u8; 3],
    rgb: &mut [u8],
    width: u16,
    height: u16,
) {
    let width = usize::from(width);
    let height = usize::from(height);
    let width_i = i64::try_from(width).unwrap_or(i64::MAX);
    let height_i = i64::try_from(height).unwrap_or(i64::MAX);

    for row in 0..mask.h {
        for col in 0..mask.w {
            let Some(idx) = row.checked_mul(mask.w).and_then(|n| n.checked_add(col)) else {
                continue;
            };
            let Some(coverage) = mask.a.get(idx) else {
                continue;
            };

            let alpha = coverage.clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }

            let Some(col_i) = i64::try_from(col).ok() else {
                continue;
            };
            let Some(row_i) = i64::try_from(row).ok() else {
                continue;
            };

            let dx = i64::from(mask_x).saturating_add(col_i);
            let dy = i64::from(mask_y).saturating_add(row_i);

            if dx < 0 || dx >= width_i || dy < 0 || dy >= height_i {
                continue;
            }

            let Some(x) = usize::try_from(dx).ok() else {
                continue;
            };
            let Some(y) = usize::try_from(dy).ok() else {
                continue;
            };

            blend_pixel(rgb, width, x, y, color, alpha);
        }
    }
}

pub(crate) fn blend_pixel(
    rgb: &mut [u8],
    width: usize,
    x: usize,
    y: usize,
    color: [u8; 3],
    alpha: f32,
) {
    let Some(x_base) = x.checked_mul(3) else {
        return;
    };
    let Some(row) = y.checked_mul(width).and_then(|n| n.checked_mul(3)) else {
        return;
    };
    let Some(base) = row.checked_add(x_base) else {
        return;
    };
    let Some(end) = base.checked_add(3) else {
        return;
    };
    let Some([r, g, b]) = rgb.get_mut(base..end) else {
        return;
    };

    let [cr, cg, cb] = color;
    *r = blend_channel(*r, cr, alpha);
    *g = blend_channel(*g, cg, alpha);
    *b = blend_channel(*b, cb, alpha);
}

fn blend_channel(old: u8, color: u8, alpha: f32) -> u8 {
    if alpha <= 0.0 {
        return old;
    }
    if alpha >= 1.0 {
        return color;
    }

    let old_f = f32::from(old);
    let color_f = f32::from(color);
    let value = old_f + (color_f - old_f) * alpha;

    {
        let _ = old;
        value.round().clamp(0.0, 255.0) as u8
    }
}

#[cfg(test)]
mod scale_tests {
    use super::{Rect, SourceImage, blend_scaled_into, scale_bilinear};

    /// M6.819: a layer of a PSD of 1920 x 1080 with fine detail in its transparency (lines a pixel thick, a pixel apart)
    /// on a DVD's menu: the lines become an even half of their colour (sampled two by two, some kept their colour and
    /// some were gone), and what is clear stays as it was.
    #[test]
    fn a_layer_is_scaled_with_the_filter() {
        let (width, height) = (1920usize, 1080usize);
        let data: Vec<u8> = (0..height)
            .flat_map(|y| {
                (0..width).flat_map(move |x| {
                    let there = x < width / 2 && (x + y) % 2 == 0;
                    [255, 255, 255, if there { 255 } else { 0 }]
                })
            })
            .collect();
        let layer = SourceImage {
            data,
            width,
            height,
            channels: 4,
        };
        let mut rgb = vec![0u8; 720 * 480 * 3];
        let whole = Rect {
            x: 0,
            y: 0,
            w: 720,
            h: 480,
        };
        blend_scaled_into(&layer, whole, 720, 480, &mut rgb);
        for (index, pixel) in rgb.chunks(3).enumerate() {
            let x = index % 720;
            // Away from the edge between the two halves.
            if x < 350 {
                assert!(pixel[0] >= 100 && pixel[0] <= 155, "{x}: {pixel:?}");
            } else if x >= 370 {
                assert_eq!(pixel, [0, 0, 0], "{x}");
            }
        }
    }

    /// M6.1012: a picture scaled a row at a time is the one each output pixel's own sums give, larger and smaller, with
    /// and without an alpha channel.
    #[test]
    fn a_picture_scaled_by_rows_is_the_one_scaled_by_pixels() {
        use disccraft_photo::taps::{Enlarge, ONE, Taps, axis_taps};
        // What each pixel of the source counts for in the output pixel `(x, y)`, across and then down.
        fn sums<const N: usize>(
            (columns, rows): (&[Taps], &[Taps]),
            (x, y): (usize, usize),
            pixel: &dyn Fn(usize, usize) -> [f32; N],
        ) -> [f32; N] {
            let mut sum = [0f32; N];
            for (down, weight) in rows[y].weights.iter().enumerate() {
                let mut across = [0f32; N];
                for (along, weight) in columns[x].weights.iter().enumerate() {
                    let pixel = pixel(columns[x].first + along, rows[y].first + down);
                    for (total, channel) in across.iter_mut().zip(pixel) {
                        *total += channel * *weight as f32 / ONE as f32;
                    }
                }
                for (total, channel) in sum.iter_mut().zip(across) {
                    *total += channel * *weight as f32 / ONE as f32;
                }
            }
            sum
        }
        let byte = |value: f32| value.round().clamp(0.0, 255.0) as u8;
        for (width, height, channels, dst_w, dst_h) in [
            (97, 61, 3, 40, 30),
            (97, 61, 4, 40, 30),
            (31, 20, 4, 88, 50),
            (64, 48, 3, 64, 20),
            (50, 40, 4, 50, 40),
            (1, 7, 4, 3, 3),
        ] {
            let mut state = 7_u32;
            let data: Vec<u8> = (0..width * height * channels)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (state >> 24) as u8
                })
                .collect();
            let source = SourceImage {
                data,
                width,
                height,
                channels,
            };
            let columns = axis_taps(width, dst_w, Enlarge::Lanczos);
            let rows = axis_taps(height, dst_h, Enlarge::Lanczos);
            let at = |x: usize, y: usize| &source.data[(y * width + x) * channels..][..channels];
            let opacity = |x: usize, y: usize| {
                let alpha = at(x, y).get(3).copied().unwrap_or(255);
                f32::from(alpha) / 255.0
            };
            let mut rgb = vec![0u8; dst_w * dst_h * 3];
            scale_bilinear(&source, dst_w as u16, dst_h as u16, &mut rgb);
            let layer = crate::graphic::scaled_rgba(&source, dst_w, dst_h).unwrap();
            for y in 0..dst_h {
                for x in 0..dst_w {
                    let over_black = sums((&columns, &rows), (x, y), &|x, y| {
                        [0, 1, 2].map(|c| f32::from(byte(f32::from(at(x, y)[c]) * opacity(x, y))))
                    });
                    let place = y * dst_w + x;
                    assert_eq!(rgb[place * 3..][..3], over_black.map(byte), "{x},{y}");
                    let [r, g, b, a] = sums((&columns, &rows), (x, y), &|x, y| {
                        let [r, g, b] = [0, 1, 2].map(|c| f32::from(at(x, y)[c]) * opacity(x, y));
                        [r, g, b, opacity(x, y)]
                    });
                    let alpha = a.clamp(0.0, 1.0);
                    let colour = |value: f32| if alpha > 0.0 { byte(value / alpha) } else { 0 };
                    let wanted = [colour(r), colour(g), colour(b), byte(alpha * 255.0)];
                    assert_eq!(layer.data[place * 4..][..4], wanted, "{x},{y}");
                }
            }
        }
    }

    /// M6.652: a background picture with fine detail (a one-pixel checkerboard) made smaller for a menu averages
    /// to grey (sampled two by two it showed a pattern); a flat one stays its colour, made larger too.
    #[test]
    fn a_menu_picture_is_scaled_with_the_filter() {
        let (width, height) = (1920usize, 1080usize);
        let data: Vec<u8> = (0..height)
            .flat_map(|y| {
                (0..width).flat_map(move |x| {
                    let value = if (x + y) % 2 == 0 { 255 } else { 0 };
                    [value, value, value]
                })
            })
            .collect();
        let source = SourceImage {
            data,
            width,
            height,
            channels: 3,
        };
        let mut rgb = vec![0u8; 720 * 480 * 3];
        scale_bilinear(&source, 720, 480, &mut rgb);
        let (low, high) = rgb
            .iter()
            .fold((255u8, 0u8), |(low, high), v| (low.min(*v), high.max(*v)));
        assert!(low >= 100 && high <= 155, "{low}..{high}");
        let flat = SourceImage {
            data: [30u8, 60, 90].repeat(16 * 9),
            width: 16,
            height: 9,
            channels: 3,
        };
        let mut rgb = vec![0u8; 720 * 480 * 3];
        scale_bilinear(&flat, 720, 480, &mut rgb);
        assert!(rgb.chunks(3).all(|pixel| pixel == [30, 60, 90]));
    }
}

#[cfg(test)]
mod spacing_tests {
    use super::{formatted_layout, japanese_spacing, side_blanks, text_style};
    use disccraft_project::{TextFormat, TextMojikumi, TextScript};

    fn format(tsume: u8, mojikumi: TextMojikumi) -> TextFormat {
        TextFormat {
            tsume,
            mojikumi,
            ..TextFormat::default()
        }
    }

    /// The characters that give room up, by their place in the text (in characters), and how much.
    fn less(text: &str, format: &TextFormat) -> Vec<(usize, f32)> {
        japanese_spacing(text, format, &|_| None)
            .into_iter()
            .map(|(range, less)| (text[..range.start].chars().count(), less))
            .collect()
    }

    #[test]
    fn tsume_and_mojikumi_close_up_japanese_characters() {
        // Nothing asked: nothing changes, whatever the text.
        assert!(japanese_spacing("あ。「い」ABC", &TextFormat::default(), &|_| None).is_empty());
        assert!(
            japanese_spacing("あ。", &format(0, TextMojikumi::PunctuationFull), &|_| {
                None
            })
            .is_empty()
        );
        // Tsume: its share of a kana's or kanji's blank, and of a punctuation mark's blank half; Latin letters
        // are left alone.
        assert_eq!(
            less("あA漢。", &format(50, TextMojikumi::None)),
            [(0, 50.0), (2, 50.0), (3, 250.0)]
        );
        // Half-width punctuation: a closing mark gives up the room after it, an opening one the room after the
        // character before it; at the head of a line there is none before it.
        assert_eq!(
            less(
                "「あ」い（う）。",
                &format(0, TextMojikumi::PunctuationHalf)
            ),
            [(2, 500.0), (3, 500.0), (6, 500.0), (7, 500.0)]
        );
        // At line ends only: the mark that ends a line, not one inside it.
        assert_eq!(
            less(
                "あ、い。
う。え",
                &format(0, TextMojikumi::LineEndHalf)
            ),
            [(3, 500.0)]
        );
        assert_eq!(
            less("あ。", &format(0, TextMojikumi::LineEndHalf)),
            [(1, 500.0)]
        );
    }

    /// M6.344: Encore's カーニング as a number changes the room between the characters: 200 (1/1000 em) makes a line
    /// wider, -100 narrower; with metric kerning on the number is not used.
    #[test]
    fn a_kerning_number_spaces_the_characters() {
        let width = |kerning: bool, manual_kerning: i16| {
            let format = TextFormat {
                kerning,
                manual_kerning,
                ..TextFormat::default()
            };
            let [x0, _, x1, _] = formatted_layout("ABCD", "", 40.0, None, &format).bounds;
            x1 - x0
        };
        let none = width(false, 0);
        assert!(
            width(false, 200) > none + 20.0,
            "{} {none}",
            width(false, 200)
        );
        assert!(
            width(false, -100) < none - 10.0,
            "{} {none}",
            width(false, -100)
        );
        assert!((width(true, 200) - width(true, 0)).abs() < 0.5);
    }

    /// M6.297: a justified line laid out with the room it was given reaches the box (a full line, so the
    /// characters are spread by tracking alone).
    #[test]
    fn a_justified_line_reaches_the_box() {
        let format = TextFormat {
            align: disccraft_project::TextAlign::Justify,
            ..TextFormat::default()
        };
        let measure = |line: &str| {
            let [x0, _, x1, _] = formatted_layout(line, "", 40.0, None, &format).bounds;
            x1 - x0
        };
        // Room for five characters and most of a sixth.
        let five = measure("あいうえお");
        let limit = five + (measure("あいうえおか") - five) * 0.6;
        let rules = crate::wrap::Rules::of(&format);
        let (lines, room) =
            crate::wrap::justify("あいうえおかきくけこさ", limit, rules, &measure, 40.0);
        let first = lines.split('\n').next().unwrap_or_default();
        assert_eq!(first, "あいうえお");
        let mine: Vec<_> = room
            .into_iter()
            .filter(|(range, _)| range.end <= first.len())
            .collect();
        assert_eq!(mine.len(), 4);
        let [x0, _, x1, _] =
            super::formatted_layout_with(first, "", 40.0, None, &format, (false, &mine)).bounds;
        assert!(((x1 - x0) - limit).abs() < 0.5, "{} {limit}", x1 - x0);
    }

    /// M6.302: a justified column of vertical text laid out with its room reaches the box's height.
    #[test]
    fn a_justified_column_reaches_the_box() {
        let format = TextFormat {
            align: disccraft_project::TextAlign::Justify,
            ..TextFormat::default()
        };
        let tall = |line: &str| {
            let [_, y0, _, y1] = crate::text_block::vertical_block(line, "", 40.0, None, &format).1;
            y1 - y0
        };
        let five = tall("あいうえお");
        let limit = five + (tall("あいうえおか") - five) * 0.6;
        let rules = crate::wrap::Rules::of(&format);
        let (lines, room) =
            crate::wrap::justify("あいうえおかきくけこさ", limit, rules, &tall, 40.0);
        let first = lines.split('\n').next().unwrap_or_default();
        assert_eq!(first, "あいうえお");
        let mine: Vec<_> = room
            .into_iter()
            .filter(|(range, _)| range.end <= first.len())
            .collect();
        let [_, y0, _, y1] =
            crate::text_block::vertical_block_with(first, "", 40.0, None, &format, &mine).1;
        assert!(((y1 - y0) - limit).abs() < 0.5, "{} {limit}", y1 - y0);
    }

    #[test]
    fn a_line_set_closer_is_narrower() {
        let width = |format: &TextFormat| {
            let laid = formatted_layout("あいう。", "", 40.0, None, format);
            laid.bounds[2] - laid.bounds[0]
        };
        let plain = width(&TextFormat::default());
        let tsume = width(&format(100, TextMojikumi::None));
        let half = width(&format(0, TextMojikumi::LineEndHalf));
        // M6.345: tsume takes each glyph's own blanks out: after あ and い theirs and the next one's, after う its
        // own (a punctuation mark follows), and the full stop's right blank (1/1000 em; 40 px an em).
        let style = text_style("", 40.0);
        let blank = |c: char| side_blanks(&style, c).unwrap_or((0.0, 0.0));
        let blanks = blank('あ').1
            + blank('い').0
            + blank('い').1
            + blank('う').0
            + blank('う').1
            + blank('。').1;
        let expected = blanks * 40.0 / 1000.0;
        assert!(expected > 10.0, "{expected}");
        assert!(
            (plain - tsume - expected).abs() < 1.0,
            "{plain} {tsume} {expected}"
        );
        // The half-width full stop gives up half an em, 20 px.
        assert!((plain - half - 20.0).abs() < 1.0, "{plain} {half}");
    }

    /// M6.345: a glyph's blanks are measured from its outline (each inside its advance; which side a punctuation
    /// mark's blank is on depends on the font, so it is not asked here); a space has no outline.
    #[test]
    fn blanks_are_measured_glyph_by_glyph() {
        let style = text_style("", 40.0);
        for c in ['あ', '漢', '。', '「'] {
            let (left, right) = side_blanks(&style, c).unwrap_or((-1.0, -1.0));
            assert!(
                left >= 0.0 && right >= 0.0 && left + right < 1000.0,
                "{c} {left} {right}"
            );
        }
        assert_eq!(side_blanks(&style, ' '), None);
    }

    /// M6.313: Encore's 行送り. 自動 sets the lines 120 % of the size apart whatever the font's own line height
    /// (Encore CS6: 100 px text, baselines 120 px apart); a pitch puts the baselines that far apart (150 px: 150)
    /// and leaves the first line where it is. The extra leading of older projects adds to it. A vertical text's
    /// columns are as far apart.
    #[test]
    fn lines_are_the_line_pitch_apart() {
        let baselines = |format: &TextFormat| -> Vec<f32> {
            formatted_layout("Hg\nHg\nHg", "", 100.0, None, format)
                .lines
                .iter()
                .map(|line| line.baseline)
                .collect()
        };
        let gaps = |format: &TextFormat| -> Vec<f32> {
            baselines(format)
                .windows(2)
                .filter_map(|pair| Some(pair.get(1)? - pair.first()?))
                .collect()
        };
        let near = |gaps: Vec<f32>, want: f32| {
            gaps.len() == 2 && gaps.iter().all(|gap| (gap - want).abs() < 0.01)
        };
        let auto = TextFormat::default();
        assert!(near(gaps(&auto), 120.0), "{:?}", gaps(&auto));
        let fixed = TextFormat {
            line_pitch: Some(150),
            ..TextFormat::default()
        };
        assert!(near(gaps(&fixed), 150.0), "{:?}", gaps(&fixed));
        assert_eq!(
            baselines(&fixed).first().copied(),
            baselines(&auto).first().copied()
        );
        let older = TextFormat {
            leading: 10,
            ..TextFormat::default()
        };
        assert!(near(gaps(&older), 130.0), "{:?}", gaps(&older));
        // Superscript: the full size's pitch.
        let small = TextFormat {
            script: TextScript::Superscript,
            ..TextFormat::default()
        };
        assert!(near(gaps(&small), 120.0), "{:?}", gaps(&small));

        let width = |format: &TextFormat| {
            let [x0, _, x1, _] =
                crate::text_block::vertical_block("あ\nい", "", 40.0, None, format).1;
            x1 - x0
        };
        let tall = TextFormat {
            line_pitch: Some(80),
            ..TextFormat::default()
        };
        // Each column as wide as the pitch: 自動 2 x 48 px, then 2 x 80.
        let (auto, tall) = (width(&TextFormat::default()), width(&tall));
        assert!((auto - 96.0).abs() < 0.5, "{auto}");
        assert!((tall - 160.0).abs() < 0.5, "{tall}");
    }
}

#[cfg(test)]
mod alpha_tests {
    use super::load_image;
    use disccraft_project::Project;

    /// M6.797: a grey and a 16-bit PNG are read as a menu's background, and a button's subpicture from a grey one: they
    /// had been refused, and the menu with them.
    #[test]
    fn grey_and_16_bit_pngs_are_read() -> Result<(), Box<dyn std::error::Error>> {
        use png::{BitDepth, ColorType};
        let dir = disccraft_test_support::TempDir::new("menu-grey-png")?;
        let write = |name: &str, color, depth, data: &[u8]| {
            let path = dir.path().join(name);
            let file = std::io::BufWriter::new(std::fs::File::create(&path)?);
            let mut encoder = png::Encoder::new(file, 4, 1);
            encoder.set_color(color);
            encoder.set_depth(depth);
            encoder.write_header()?.write_image_data(data)?;
            Ok::<_, Box<dyn std::error::Error>>(path)
        };
        let grey = write(
            "grey.png",
            ColorType::Grayscale,
            BitDepth::Eight,
            &[0, 60, 128, 250],
        )?;
        let deep: Vec<u8> = [200u16, 40, 60]
            .repeat(4)
            .into_iter()
            .flat_map(|value| (value * 257).to_be_bytes())
            .collect();
        let deep = write("deep.png", ColorType::Rgb, BitDepth::Sixteen, &deep)?;
        let mut project = Project::default();
        for (path, first, last) in [
            (&grey, [0, 0, 0, 255], [250, 250, 250, 255]),
            (&deep, [200, 40, 60, 255], [200, 40, 60, 255]),
        ] {
            let id = project.add_asset(path)?;
            let image = load_image(&project, id, 720, 480)?;
            assert_eq!((image.width, image.height, image.channels), (4, 1, 4));
            assert_eq!(image.data.get(..4), Some(&first[..]));
            assert_eq!(image.data.get(12..), Some(&last[..]));
        }
        // Black is no part of a picture without an alpha channel; the rest by how light it is.
        assert_eq!(super::subpicture_from_png(&grey)?, (4, 1, vec![0, 1, 2, 3]));
        Ok(())
    }

    /// M6.1049: a PNG whose Exif data say how it is turned or mirrored is upright on a menu, as in a title (it was drawn as
    /// it is stored).
    #[test]
    fn a_png_stored_turned_is_upright() -> Result<(), Box<dyn std::error::Error>> {
        use png::{BitDepth, ColorType};
        let dir = disccraft_test_support::TempDir::new("menu-turned-png")?;
        // Three letters wide and two high, as stored: ABC, DEF. Exif says which side of the picture its first row and its
        // first column are.
        let shown = [
            (1u8, 3, "ABCDEF"),
            (2, 3, "CBAFED"),
            (3, 3, "FEDCBA"),
            (4, 3, "DEFABC"),
            (5, 2, "ADBECF"),
            (6, 2, "DAEBFC"),
            (7, 2, "FCEBDA"),
            (8, 2, "CFBEAD"),
        ];
        let colour = |letter: u8| [letter, 255 - letter, 40];
        for (orientation, width, letters) in shown {
            for (color, depth) in [
                (ColorType::Rgb, BitDepth::Eight),
                (ColorType::Rgba, BitDepth::Eight),
                (ColorType::Rgb, BitDepth::Sixteen),
            ] {
                let path = dir
                    .path()
                    .join(format!("{orientation}{color:?}{depth:?}.png"));
                let mut encoder = png::Encoder::new(std::fs::File::create(&path)?, 3, 2);
                encoder.set_color(color);
                encoder.set_depth(depth);
                let mut writer = encoder.write_header()?;
                let mut exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
                exif.extend([orientation, 0, 0, 0, 0, 0, 0, 0]);
                writer.write_chunk(png::chunk::ChunkType(*b"eXIf"), &exif)?;
                let alpha = (color == ColorType::Rgba).then_some(255);
                let samples = b"ABCDEF"
                    .iter()
                    .flat_map(|letter| colour(*letter).into_iter().chain(alpha));
                let data: Vec<u8> = if depth == BitDepth::Sixteen {
                    samples.flat_map(|sample| [sample, sample]).collect()
                } else {
                    samples.collect()
                };
                writer.write_image_data(&data)?;
                writer.finish()?;
                let mut project = Project::default();
                let id = project.add_asset(&path)?;
                let image = load_image(&project, id, 720, 480)?;
                let found: Vec<u8> = image.data.chunks(image.channels).map(|p| p[0]).collect();
                assert_eq!(
                    (image.width, String::from_utf8_lossy(&found).as_ref()),
                    (width, letters),
                    "{orientation} {color:?} {depth:?}"
                );
            }
        }
        Ok(())
    }

    /// M6.294: a picture whose alpha channel is ignored (Interpret Footage) is drawn opaque, its colours as they
    /// are; otherwise its alpha is kept.
    #[test]
    fn an_ignored_alpha_channel_is_opaque() -> Result<(), Box<dyn std::error::Error>> {
        let dir =
            std::env::temp_dir().join(format!("disccraft-ignore-alpha-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("half.png");
        let file = std::io::BufWriter::new(std::fs::File::create(&path)?);
        let mut encoder = png::Encoder::new(file, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()?
            .write_image_data(&[200, 100, 50, 128, 10, 20, 30, 0])?;
        let mut project = Project::default();
        let id = project.add_asset(&path)?;
        let alpha = |project: &Project| -> Result<Vec<u8>, Box<dyn std::error::Error>> {
            let image = load_image(project, id, 720, 480)?;
            assert_eq!(image.channels, 4);
            Ok(image
                .data
                .chunks(4)
                .filter_map(|pixel| pixel.get(3).copied())
                .collect())
        };
        assert_eq!(alpha(&project)?, vec![128, 0]);
        if let Some(asset) = project.assets.get_mut(&id) {
            asset.ignore_alpha = true;
        }
        assert_eq!(alpha(&project)?, vec![255, 255]);
        assert_eq!(
            load_image(&project, id, 720, 480)?.data,
            vec![200, 100, 50, 255, 10, 20, 30, 255]
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}

/// M6.835: characters that a menu text's font lacks.
#[cfg(test)]
mod borrowed_tests {
    use super::{characters_without_a_font, text_rgba};
    use disccraft_project::{Menu, MenuText};

    /// A menu with one `text` in `font` (its first character red with `red`), and nothing else.
    fn menu(text: &str, font: Option<&str>, red: bool) -> Menu {
        let spans = match red {
            true => serde_json::json!([{ "start": 0, "end": 1, "color": [255, 0, 0] }]),
            false => serde_json::json!([]),
        };
        let text: MenuText = serde_json::from_value(serde_json::json!({
            "text": text, "x": 40, "y": 40, "size": 60, "font": font, "spans": spans,
        }))
        .unwrap();
        Menu {
            texts: vec![text],
            buttons: Vec::new(),
            ..Menu::default()
        }
    }

    fn drawn(text: &str, font: Option<&str>, red: bool) -> Vec<u8> {
        let menu = menu(text, font, red);
        text_rgba(&menu, &menu.texts[0], 720, 480)
    }

    /// Korean, Thai, Hindi and pictographs were all the same box, in every font; now each is drawn in a font that has
    /// it.
    #[test]
    fn characters_that_were_boxes_are_drawn_in_another_font() {
        let arial = Some("Arial");
        for (font, text) in [("Arial", "한국"), ("Yu Gothic UI", "กม")] {
            let families = borrowed(text, font, 40.0);
            assert!(!cfg!(windows) || families.len() == 1, "{text} {families:?}");
        }
        for (font, first, second) in [
            (None, "한", "국"),
            (arial, "한", "국"),
            (arial, "ก", "ม"),
            (None, "म", "न"),
            (None, "😀", "🎬"),
        ] {
            let mut both = menu(&format!("{first}{second}"), font, false);
            let missing = characters_without_a_font(&both);
            if !missing.is_empty() {
                // A computer without a font for them; Windows has one for each.
                if cfg!(windows) {
                    panic!("{missing:?}");
                }
                continue;
            }
            let (a, b) = (drawn(first, font, false), drawn(second, font, false));
            assert!(
                a.iter().any(|value| *value > 0) && a != b,
                "{first} {second}"
            );
            // With a colour of its own, and in a vertical text.
            let red = |rgba: &[u8]| {
                let (pixels, _) = rgba.as_chunks::<4>();
                pixels
                    .iter()
                    .any(|[r, g, _, alpha]| *r > 200 && *g < 50 && *alpha > 200)
            };
            assert!(red(&drawn(&format!("{first}A"), font, true)), "{first}");
            assert!(!red(&drawn(&format!("{first}A"), font, false)), "{first}");
            both.texts[0].vertical = true;
            let vertical = text_rgba(&both, &both.texts[0], 720, 480);
            both.texts[0].text = format!("{second}{first}");
            let other = text_rgba(&both, &both.texts[0], 720, 480);
            assert!(vertical != other, "{first} {second}");
        }
    }

    /// The families the parts of `text` are borrowed from, in `font` and `size`.
    fn borrowed(text: &str, font: &str, size: f32) -> Vec<(std::ops::Range<usize>, String)> {
        let format = disccraft_project::TextFormat::default();
        let setting = (size, None, &format);
        let (laid, ranges) = super::formatted_layout_spans(text, font, setting, (false, &[]), &[]);
        let family = |range: &std::ops::Range<usize>| {
            let mut glyphs = laid.glyphs.iter();
            let first = glyphs.find(|glyph| range.contains(&glyph.cluster));
            let face = first.map(|glyph| filmcraft_text::fonts::face(glyph.face));
            face.map_or_else(String::new, |face| face.info.family.clone())
        };
        ranges
            .into_iter()
            .map(|range| (range.clone(), family(&range)))
            .collect()
    }

    /// The text engine draws a character that the chosen font lacks in any font that something has read before, and
    /// as a box when nothing has: the editor and a build of the same menu differed. The family is the same now
    /// whatever was read, and a character that the fonts of the engine have is left to them.
    #[test]
    fn a_borrowed_character_is_in_the_same_font_whatever_was_drawn_before() {
        let texts = [("Arial", "A漢字B", 1..7), ("Yu Gothic", "한국", 0..6)];
        let first = texts
            .clone()
            .map(|(font, text, _)| borrowed(text, font, 40.0));
        // What the window of the editor does sooner or later: it reads other fonts that have them.
        for family in ["MS Mincho", "Batang", "SimSun", "Gulim", "Meiryo"] {
            let found = filmcraft_text::fonts::resolve(family, "Regular");
            filmcraft_text::fonts::face(found.face).has_char('漢');
        }
        for ((font, text, range), first) in texts.into_iter().zip(first) {
            // Another size, as layouts are kept.
            let second = borrowed(text, font, 41.0);
            assert_eq!(first, second, "{font} {text}");
            if cfg!(windows) {
                let ranges: Vec<_> = first.iter().map(|(range, _)| range.clone()).collect();
                assert_eq!(ranges, [range], "{font} {text}");
            }
        }
        for text in ["A⇒B", "AB", "\u{200b}a\tb"] {
            assert_eq!(borrowed(text, "Arial", 40.0), [], "{text}");
        }
        // Japanese letters given an English font in a text of a Japanese one stay in the text's font.
        let style = super::text_style("MS Mincho", 40.0);
        let arial = filmcraft_text::StyleRun {
            range: 3..9,
            style: super::text_style("Arial", 40.0),
        };
        let paragraph = filmcraft_text::ParagraphStyle::default();
        let given = [arial];
        let laid = filmcraft_text::layout_rich("日本語", &style, &given, &paragraph);
        let lent = crate::borrowed::runs("日本語", &style, &given, &laid);
        if cfg!(windows) {
            let lent: Vec<_> = lent
                .iter()
                .map(|run| (run.range.clone(), &*run.style.family))
                .collect();
            assert_eq!(lent, [(3..9, "MS Mincho")]);
        }
    }

    /// The lines of a text stand as far apart when one has characters from another font (higher ones pushed them
    /// apart), with their letters and their underlines.
    #[test]
    fn borrowed_characters_keep_the_lines_apart() {
        type Lines = (Vec<f32>, Vec<[f32; 2]>);
        let lines = |text: &str, font: &str| -> Lines {
            let format = disccraft_project::TextFormat {
                underline: true,
                ..Default::default()
            };
            let setting = (40.0, None, &format);
            let (laid, _) = super::formatted_layout_spans(text, font, setting, (false, &[]), &[]);
            for line in &laid.lines {
                let mut letters = laid.glyphs[line.glyphs.clone()].iter();
                assert!(
                    letters.all(|glyph| glyph.y == line.baseline),
                    "{font} {text}"
                );
            }
            // One underline for a line, though it is made of one for each font.
            let mut under: Vec<_> = laid
                .underlines
                .iter()
                .map(|[_, y0, _, y1]| [*y0, *y1])
                .collect();
            under.dedup();
            (laid.lines.iter().map(|line| line.baseline).collect(), under)
        };
        for (font, text) in [
            ("Arial", "A\n한국\nA"),
            ("Arial", "กม\nA\n한"),
            ("Yu Gothic", "A\nB한국\nA"),
        ] {
            assert_eq!(lines(text, font), lines("A\nB\nA", font), "{font} {text}");
        }
    }

    /// The check names what no font has, in texts and in buttons, and nothing that another font has.
    #[test]
    fn characters_without_any_font_are_found_in_a_menu() {
        let mut menu = menu("A\u{f0000}\n\u{f0000} 한", Some("Arial"), false);
        let mut project = disccraft_project::Project::default();
        let id = project.add_menu(None).unwrap();
        project
            .add_button(
                id,
                "\u{f0001}".to_owned(),
                None,
                disccraft_project::Link::NotSet,
            )
            .unwrap();
        menu.buttons = project.menu(id).unwrap().buttons.clone();
        if cfg!(windows) {
            assert_eq!(characters_without_a_font(&menu), ['\u{f0000}', '\u{f0001}']);
        }
        menu.texts[0].hidden = true;
        menu.buttons[0].hidden = true;
        assert!(characters_without_a_font(&menu).is_empty());
    }
}
