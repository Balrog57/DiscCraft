//! PhotoCraft 連携: PSD の読み込みと合成、Encore 互換のレイヤー名によるメニューのボタン認識。
//!
//! 層: L0（docs/architecture.md §5）。
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::path::Path;

use photocraft_compose::{Buffer, flatten, render_layer};
use photocraft_doc::{Document, Layer, LayerContent};
use photocraft_geom::Rect;
use photocraft_raster::Rgba8Image;

/// Straight-alpha 8-bit RGBA image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image8 {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Row-major RGBA bytes.
    pub rgba: Vec<u8>,
}

mod apart;
mod doc_cache;
mod jpeg;
mod reduced;
mod still;
mod svg;
pub mod taps;
mod write;

pub use reduced::{LARGE_PICTURE, ReducedPicture, reduced_picture, small_picture};
pub use still::{OwnStill, Turn, is_flat_picture, is_turned_png, own_still};
pub use svg::{is_svg, render_svg_fill, render_svg_fit};
pub use write::{
    MaskedGroup, PsdAdditions, PsdAntialias, PsdButtonAddition, PsdCaps, PsdCharStyle, PsdLayer,
    PsdScript, PsdShadow, PsdText, PsdTextAlign, SetPlace, page_group_name, write_layered_psd,
    write_masked_psd, write_psd_over,
};

/// Errors returned by this crate.
#[derive(Debug, thiserror::Error)]
pub enum PhotoError {
    /// File-system or PhotoCraft import failure.
    #[error("{path}: {message}")]
    Io {
        /// Path that failed.
        path: String,
        /// Error message.
        message: String,
    },
    /// Invalid PSD data or unsupported canvas size.
    #[error("PSD: {0}")]
    Invalid(String),
}

/// What a PSD button is, by its group name's prefix: `(+)` an ordinary button, and Encore's chapter index buttons
/// `(+#)` a chapter, `(+>)` the next page and `(+<)` the previous page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PsdButtonKind {
    /// `(+)`.
    #[default]
    Normal,
    /// `(+#)`.
    Chapter,
    /// `(+>)`.
    Next,
    /// `(+<)`.
    Previous,
}

/// A menu button found in a PSD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdButton {
    /// Button name from the Encore-compatible group name.
    pub name: String,
    /// Its kind by the group name's prefix.
    pub kind: PsdButtonKind,
    /// X coordinate relative to the canvas origin.
    pub x: u32,
    /// Y coordinate relative to the canvas origin.
    pub y: u32,
    /// Button width in pixels.
    pub width: u32,
    /// Button height in pixels.
    pub height: u32,
    /// Optional cropped highlight subpicture.
    pub highlight: Option<Image8>,
    /// The button's video thumbnail (Encore's `(%)` layer in the set): x, y, width and height on the canvas of
    /// what the layer covers.
    pub thumbnail: Option<[u32; 4]>,
    /// The button's subpicture (its `(=1)` / `(=2)` / `(=3)` layers) over the button's area.
    pub subpicture: Option<PsdSubpicture>,
    /// The PSD layer id (`lyid`) of its `(+)` group, when the PSD has one (Photoshop and PhotoCraft keep it while
    /// the group is edited, moved or renamed, and give a copy a new one; M10.49).
    pub layer_id: Option<u32>,
}

/// A PSD button's subpicture (Encore's `(=1)` / `(=2)` / `(=3)` layers): which colour of the colour set each pixel
/// of the button's area is drawn in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdSubpicture {
    /// Width in pixels (the button's).
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Each pixel the number of the topmost subpicture layer drawn there (half opaque or more; the layer's own
    /// colour does not matter), 0 where none is.
    pub values: Vec<u8>,
    /// The colour of each subpicture layer (`(=1)` to `(=3)`): its last opaque pixel, as Encore takes it. Encore's
    /// automatic colour set uses them.
    pub colors: [Option<[u8; 3]>; 3],
    /// Each subpicture layer (`(=1)` to `(=3)`) as it is, in its own colours over the button's area: straight-alpha
    /// RGBA, `width * height * 4` bytes, the layers of one number laid over each other (M6.335: a Blu-ray menu's
    /// rich-colour highlights show them); `None` where the button has no such layer.
    pub layers: [Option<Vec<u8>>; 3],
}

/// A menu read from a PSD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdMenu {
    /// Canvas width in pixels.
    pub width: u32,
    /// Canvas height in pixels.
    pub height: u32,
    /// Background composite with highlight layers hidden.
    pub background: Image8,
    /// Buttons in Encore's numbering: from the bottom of the layer stack up (the lowest `(+)` group is button 1,
    /// wherever it lies on the screen). With pages ([`PsdMenu::pages`]), the first page's: the top level's.
    pub buttons: Vec<PsdButton>,
    /// The later pages (Encore's `(#)` groups at the top level, the lowest first, M10.27): each one's name (after
    /// `(#)`) and its buttons. Empty for a menu of one page.
    pub pages: Vec<(String, Vec<PsdButton>)>,
}

/// A menu PSD's pictures by page (Encore's `(#)` groups, M10.27): what every page shows, and what each page
/// draws over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdPages {
    /// The layers outside the pages that are not buttons, highlight layers hidden: the picture under every page.
    /// The button sets inside a group of these are left out too (M6.536: drawn one by one where their buttons are,
    /// they also stayed where the PSD had them). The layers above every button set and page are [`PsdPages::over`].
    pub shared: Image8,
    /// The layers outside the pages and buttons that lie above every button set and page (a frame or a shade over the
    /// whole menu), drawn over the buttons as the PSD stacks them (M6.536: they were drawn under them); `None` when
    /// there are none.
    pub over: Option<Image8>,
    /// Each page's own buttons over transparency, highlight layers hidden: page 0 the top level's `(+)` groups, then
    /// the button sets in each shown `(#)` group (a hidden one is no page), the lowest first. What else a `(#)` group
    /// draws is left out, as on Encore's Blu-ray discs.
    pub pages: Vec<Image8>,
    /// Each page's button sets one by one (M6.517), in the order [`load_psd_menu`] gives the buttons: Encore's button
    /// set, whose layers move and scale with the button.
    pub buttons: Vec<Vec<PsdButtonPicture>>,
}

/// One button set of a menu PSD as its own pictures (M6.517): what it shows, to be drawn where its button is now
/// (moved or resized since), as Encore moves and scales a button set's layers with the button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdButtonPicture {
    /// The set's layer id (`lyid`), as [`PsdButton::layer_id`].
    pub layer_id: Option<u32>,
    /// The button's name (after `(+)`), as [`PsdButton::name`].
    pub name: String,
    /// The button's place on the canvas (x, y, width, height), as [`PsdButton`] has it: what `picture` covers.
    pub bounds: [u32; 4],
    /// What the set shows over `bounds`, its highlight layers and its video frame left out, over transparency.
    pub picture: Image8,
    /// The set's video frame (its `(%)` layer as it is shown, Encore's frame the video fills) and the frame's place
    /// on the canvas; `None` for a set without a shown `(%)` layer.
    pub frame: Option<([u32; 4], Image8)>,
}

/// One layer of a PSD's layer tree, as Encore's Layers panel lists it (M10.47).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdTreeNode {
    /// The layer's name as the PSD has it.
    pub name: String,
    /// Whether it is shown (the eye).
    pub visible: bool,
    /// Whether it is a group.
    pub group: bool,
    /// A `(#)` group that is a page: its page number (1 for the lowest), as [`load_psd_menu`] numbers its pages.
    pub page: Option<usize>,
    /// A button set (`(+)` and Encore's chapter index sets): its page (0 for the top level's buttons) and its number
    /// in the page (0 for the lowest), as [`load_psd_menu`] reads the buttons.
    pub button: Option<(usize, usize)>,
    /// The group's layers, the top one first.
    pub children: Vec<PsdTreeNode>,
}

const MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;
pub(crate) const MAX_DIMENSION: u32 = 8192;
/// Encore's button sets: `(+)`, and those of a chapter index Encore writes, `(+#)` (a chapter), `(+>)` (to the next
/// page) and `(+<)` (to the previous page) (docs/encore-behavior.md 9.5b; issue #13: an Encore menu's PSD lost them).
const BUTTON_PREFIXES: [&str; 4] = ["(+)", "(+#)", "(+>)", "(+<)"];
/// Encore's prefix of a menu page's layer group.
const PAGE_PREFIX: &str = "(#)";

/// Whether the path looks like a Photoshop document (`.psd` / `.psb`, case-insensitive).
pub fn is_psd(path: &Path) -> bool {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) => ext.eq_ignore_ascii_case("psd") || ext.eq_ignore_ascii_case("psb"),
        None => false,
    }
}

/// Whether the path looks like a PhotoCraft document (`.pcraft`, PhotoCraft's own format; case-insensitive).
pub fn is_pcraft(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pcraft"))
}

/// Whether the path looks like a layered document DiscCraft reads as a picture or a menu: a Photoshop document
/// or a PhotoCraft one. Both go through PhotoCraft's own reader and compositor.
pub fn is_document(path: &Path) -> bool {
    is_psd(path) || is_pcraft(path)
}

/// Read a PSD / PSB file and composite every visible layer (PhotoCraft's compositor: blend modes, opacity, masks, groups).
pub fn load_image(path: &Path) -> Result<Image8, PhotoError> {
    let loaded = load_shared(path)?;
    // (Others may wait for the picture as for the document: a source of a photo with a colour profile makes it once. M6.1106)
    apart::apart(|| {
        let (doc, canvas) = (&loaded.doc, loaded.canvas);
        let image = image_from_rgba8(flatten(doc).to_rgba8())?;
        validate_image_size(&image, canvas)?;
        Ok(still::DocumentColours::of(doc).shown(image))
    })
}

/// Read a PSD / PSB as a menu background: every visible layer except the highlight layers (`(=1)`, `(=2)`, `(=3)`),
/// which are subpictures, not part of the picture.
pub fn load_menu_background(path: &Path) -> Result<Image8, PhotoError> {
    let loaded = load_shared(path)?;
    let (doc, canvas) = (&loaded.doc, loaded.canvas);
    render_background(doc, canvas)
}

/// Read a menu PSD that follows the Encore-compatible layer naming.
pub fn load_psd_menu(path: &Path) -> Result<PsdMenu, PhotoError> {
    let loaded = load_shared(path)?;
    let (doc, canvas) = (&loaded.doc, loaded.canvas);
    let background = render_background(doc, canvas)?;
    let mut buttons = Vec::new();
    let paged = doc.layers.iter().any(is_page_group);

    // With pages, the top level's buttons are the first page's, and each page group's are its own.
    for layer in collect_button_layers(&doc.layers, paged) {
        if let Some(button) = build_button(layer, canvas) {
            buttons.push(button);
        }
    }
    let pages = doc
        .layers
        .iter()
        .filter(|layer| is_page_group(layer))
        .map(|layer| {
            let name = page_name(&layer.name).unwrap_or_default();
            let buttons = match &layer.content {
                LayerContent::Group(group) => collect_button_layers(&group.children, false)
                    .into_iter()
                    .filter_map(|layer| build_button(layer, canvas))
                    .collect(),
                _ => Vec::new(),
            };
            (name, buttons)
        })
        .collect();

    let width = rect_width_u32(canvas)
        .ok_or_else(|| PhotoError::Invalid("invalid canvas width".to_string()))?;
    let height = rect_height_u32(canvas)
        .ok_or_else(|| PhotoError::Invalid("invalid canvas height".to_string()))?;

    Ok(PsdMenu {
        width,
        height,
        background,
        buttons,
        pages,
    })
}

/// The layer tree of the PSD at `path`, the top layer first (M10.47, Encore's Layers panel): each layer's name and
/// eye, the pages and the button sets numbered as [`load_psd_menu`] numbers them.
///
/// # Errors
///
/// As [`load_psd_menu`].
pub fn psd_layer_tree(path: &Path) -> Result<Vec<PsdTreeNode>, PhotoError> {
    let loaded = load_shared(path)?;
    let doc = &loaded.doc;
    let paged = doc.layers.iter().any(is_page_group);
    let mut pages = 0usize;
    let mut top_buttons = 0usize;
    // Bottom to top, as the document keeps its layers and as the pages and buttons are numbered.
    let mut nodes: Vec<PsdTreeNode> = doc
        .layers
        .iter()
        .map(|layer| {
            if paged && is_page_group(layer) {
                pages = pages.saturating_add(1);
                let mut buttons = 0usize;
                tree_node(layer, Some((pages, &mut buttons)), (Some(pages), true))
            } else {
                tree_node(layer, Some((0, &mut top_buttons)), (None, true))
            }
        })
        .collect();
    nodes.reverse();
    Ok(nodes)
}

/// `layer` as a tree node; `buttons`: the page its button sets are numbered in and the count so far (`None` inside a
/// set, or in a `(#)` group that is no page, whose groups are no buttons); `page`: the page it is; `top`: at the
/// document's top level (where a `(#)` group is a page or nothing, as [`collect_button_layers`] reads it).
fn tree_node(
    layer: &Layer,
    mut buttons: Option<(usize, &mut usize)>,
    (page, top): (Option<usize>, bool),
) -> PsdTreeNode {
    let LayerContent::Group(group) = &layer.content else {
        return PsdTreeNode {
            name: layer.name.clone(),
            visible: layer.visible,
            group: false,
            page,
            button: None,
            children: Vec::new(),
        };
    };
    let mut button = None;
    let inner = if is_button_name(&layer.name) {
        if let Some((page, count)) = buttons.as_mut() {
            button = Some((*page, **count));
            **count = count.saturating_add(1);
        }
        None
    } else if is_page_name(&layer.name) && page.is_none() && (top || !layer.visible) {
        // A `(#)` group that is no page: a hidden one, or one at the top level of a menu without pages shown.
        None
    } else {
        buttons
    };
    let mut inner = inner;
    let mut children: Vec<PsdTreeNode> = group
        .children
        .iter()
        .map(|child| {
            tree_node(
                child,
                inner.as_mut().map(|(page, count)| (*page, &mut **count)),
                (None, false),
            )
        })
        .collect();
    children.reverse();
    PsdTreeNode {
        name: layer.name.clone(),
        visible: layer.visible,
        group: true,
        page,
        button,
        children,
    }
}

/// How many pages the menu PSD at `path` has: 1, and one more for each shown `(#)` group at its top level (M10.27).
///
/// # Errors
///
/// As [`load_psd_menu`].
pub fn psd_page_count(path: &Path) -> Result<usize, PhotoError> {
    let loaded = load_shared(path)?;
    let doc = &loaded.doc;
    Ok(1 + doc
        .layers
        .iter()
        .filter(|layer| is_page_group(layer))
        .count())
}

/// The size (width, height) of the picture or layered document at `path`, as PhotoCraft reads it (M6.403: a Library
/// file is placed at its own size).
///
/// # Errors
///
/// When the file cannot be read.
pub fn picture_size(path: &Path) -> Result<(u32, u32), PhotoError> {
    let loaded = load_shared(path)?;
    // (A large picture's own size, not the one it was made when it was read.)
    if let Some(size) = loaded.size {
        return Ok(size);
    }
    rect_width_u32(loaded.canvas)
        .zip(rect_height_u32(loaded.canvas))
        .ok_or_else(|| PhotoError::Invalid("invalid canvas size".to_string()))
}

/// One layer a Library layer set places (M6.405): its name, where it draws on the canvas and its picture cropped to
/// that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdPiece {
    /// The layer's name.
    pub name: String,
    /// The left edge of what it draws, on the canvas.
    pub x: u32,
    /// The top edge of what it draws, on the canvas.
    pub y: u32,
    /// What it draws.
    pub image: Image8,
}

/// The layers a Library layer set or replacement layer in the layered document at `path` places (M6.405, as Encore
/// places a layer set: each layer of its group a layer of the menu; docs/encore-behavior.md 9.18): the layers of the
/// document's one group, else of its top level, bottom to top, each cropped to what it draws (a group inside them
/// is one piece). Hidden layers and layers that draw nothing are left out. With the canvas's size.
///
/// # Errors
///
/// When the file cannot be read.
pub fn psd_pieces(path: &Path) -> Result<((u32, u32), Vec<PsdPiece>), PhotoError> {
    let loaded = load_shared(path)?;
    let (doc, canvas) = (&loaded.doc, loaded.canvas);
    let size = rect_width_u32(canvas)
        .zip(rect_height_u32(canvas))
        .ok_or_else(|| PhotoError::Invalid("invalid canvas size".to_string()))?;
    let layers: &[Layer] = match doc.layers.as_slice() {
        [only] => match &only.content {
            LayerContent::Group(group) => &group.children,
            _ => &doc.layers,
        },
        all => all,
    };
    let colours = still::DocumentColours::of(doc);
    let mut pieces = Vec::new();
    for layer in layers.iter().filter(|layer| layer.visible) {
        let buffer = render_layer(layer, canvas);
        let Some(bbox) = alpha_bbox(&buffer, canvas) else {
            continue;
        };
        let Some(image) = crop_buffer_to_image(&buffer, bbox, canvas) else {
            continue;
        };
        pieces.push(PsdPiece {
            name: layer.name.clone(),
            x: u32::try_from(bbox.x0).unwrap_or(0),
            y: u32::try_from(bbox.y0).unwrap_or(0),
            image: colours.shown(image),
        });
    }
    Ok((size, pieces))
}

/// What a file is as an item of the Library (M6.403), as Encore's Library ▸ Add Item… tells by its contents
/// (docs/encore-behavior.md 9.18).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryFileKind {
    /// A menu: a layered document with button sets and other layers.
    Menu,
    /// A button: a layered document of one button set and nothing else.
    Button,
    /// A picture: an image file, or a layered document without button sets (but the two below).
    Image,
    /// A layer set: a layered document of one group (not a button set) and nothing else.
    LayerSet,
    /// A replacement layer: a layered document of one `(!)` layer and nothing else.
    Replacement,
}

/// What the file at `path` is as a Library item (M6.403, Encore's kinds by contents): a layered document (PSD, PSB,
/// PhotoCraft) with button sets is a menu, or a button when one button set is all it has; one without is a layer set
/// when it is one group, a replacement layer when it is one `(!)` layer, else a picture; any other file is a picture.
/// The size and the name of the file do not count.
///
/// # Errors
///
/// When a layered document cannot be read.
pub fn library_file_kind(path: &Path) -> Result<LibraryFileKind, PhotoError> {
    if !is_document(path) {
        return Ok(LibraryFileKind::Image);
    }
    let loaded = load_shared(path)?;
    let doc = &loaded.doc;
    let only = match doc.layers.as_slice() {
        [only] => Some(only),
        _ => None,
    };
    let group = |layer: &Layer| matches!(layer.content, LayerContent::Group(_));
    if !collect_button_layers(&doc.layers, false).is_empty() {
        return Ok(match only {
            Some(layer) if group(layer) && is_button_name(&layer.name) => LibraryFileKind::Button,
            _ => LibraryFileKind::Menu,
        });
    }
    Ok(match only {
        Some(layer) if group(layer) => LibraryFileKind::LayerSet,
        Some(layer) if layer.name.trim_start().starts_with("(!)") => LibraryFileKind::Replacement,
        _ => LibraryFileKind::Image,
    })
}

/// The pictures of the menu PSD at `path` by page (M10.27, Encore's `(#)` groups): what every page shows and what
/// each draws over it, at the canvas size.
///
/// # Errors
///
/// As [`load_psd_menu`].
pub fn load_menu_pages(path: &Path) -> Result<PsdPages, PhotoError> {
    let loaded = load_shared(path)?;
    menu_pages(&loaded.doc, loaded.canvas)
}

/// The pictures of the menu PSD at `path` by page as [`load_menu_pages`] gives them, over a motion video (M6.402):
/// the shared picture without the PSD's bottom layer, which the video takes the place of as Encore draws a PSD menu
/// given a video (it renames that layer Background and locks it; docs/encore-behavior.md 9.18). A bottom layer that
/// is a group is kept.
///
/// # Errors
///
/// As [`load_psd_menu`].
pub fn load_menu_pages_over_video(path: &Path) -> Result<PsdPages, PhotoError> {
    let (mut doc, canvas) = load_document(path)?;
    if let Some(bottom) = doc.layers.first_mut()
        && !matches!(bottom.content, LayerContent::Group(_))
    {
        bottom.visible = false;
    }
    menu_pages(&doc, canvas)
}

fn menu_pages(doc: &Document, canvas: Rect) -> Result<PsdPages, PhotoError> {
    let colours = still::DocumentColours::of(doc);
    let render = |keep: &dyn Fn(usize, &Layer) -> bool| -> Result<Image8, PhotoError> {
        let mut doc = doc.clone();
        for (index, layer) in doc.layers.iter_mut().enumerate() {
            if !keep(index, layer) {
                layer.visible = false;
            } else if !is_page_group(layer) && !is_button_name(&layer.name) {
                // A group outside the pages and buttons: the button sets in it are drawn on their own.
                if let LayerContent::Group(group) = &mut layer.content {
                    hide_button_sets(&mut group.children);
                }
            } else if is_page_group(layer) {
                // A page shows its group's buttons (Encore hides the other pages' groups as it shows one), and only
                // them: Encore's Blu-ray pages leave out what else the group draws (docs/encore-behavior.md 9.5g).
                layer.visible = true;
                if let LayerContent::Group(group) = &mut layer.content {
                    hide_all_but_buttons(&mut group.children);
                }
            }
        }
        hide_highlights_in_layers(&mut doc.layers);
        let image = image_from_rgba8(flatten(&doc).to_rgba8())?;
        validate_image_size(&image, canvas)?;
        Ok(colours.shown(image))
    };
    // The highest layer at the top level that is a page, a button set or a group holding button sets: what lies
    // above it covers the buttons.
    let top = doc.layers.iter().rposition(holds_buttons);
    let outside = |layer: &Layer| !is_page_group(layer) && !is_button_name(&layer.name);
    let below = |index: usize| top.is_none_or(|top| index <= top);
    let shared = render(&|index, layer| outside(layer) && below(index))?;
    let over = if doc
        .layers
        .iter()
        .enumerate()
        .any(|(index, layer)| !below(index) && outside(layer) && layer.visible)
    {
        Some(render(&|index, layer| !below(index) && outside(layer))?)
    } else {
        None
    };
    let mut pages = vec![render(&|_, layer| {
        matches!(layer.content, LayerContent::Group(_)) && is_button_name(&layer.name)
    })?];
    let groups: Vec<usize> = doc
        .layers
        .iter()
        .enumerate()
        .filter(|(_, layer)| is_page_group(layer))
        .map(|(index, _)| index)
        .collect();
    for group in &groups {
        pages.push(render(&|index, _| index == *group)?);
    }
    // The sets one by one, numbered as `load_psd_menu` numbers the buttons.
    let paged = !groups.is_empty();
    let mut buttons = vec![button_pictures(
        &collect_button_layers(&doc.layers, paged),
        canvas,
        &colours,
    )];
    for group in groups {
        let sets = match doc.layers.get(group).map(|layer| &layer.content) {
            Some(LayerContent::Group(group)) => collect_button_layers(&group.children, false),
            _ => Vec::new(),
        };
        buttons.push(button_pictures(&sets, canvas, &colours));
    }
    Ok(PsdPages {
        shared,
        over,
        pages,
        buttons,
    })
}

/// Whether a top-level layer is a page, a button set, or a group with button sets in it (M6.536).
fn holds_buttons(layer: &Layer) -> bool {
    match &layer.content {
        LayerContent::Group(group) => {
            is_page_group(layer)
                || is_button_name(&layer.name)
                || (!is_page_name(&layer.name)
                    && !collect_button_layers(&group.children, false).is_empty())
        }
        _ => false,
    }
}

/// Hides the button sets among `layers` and in their groups (drawn one by one where their buttons are, M6.536).
fn hide_button_sets(layers: &mut [Layer]) {
    for layer in layers {
        if let LayerContent::Group(group) = &mut layer.content {
            if is_button_name(&layer.name) {
                layer.visible = false;
            } else {
                hide_button_sets(&mut group.children);
            }
        }
    }
}

/// The pictures of `sets` (button sets), as [`PsdButtonPicture`]s; a set that is no button or covers nothing is left
/// out, as [`load_psd_menu`] leaves its button out.
fn button_pictures(
    sets: &[Layer],
    canvas: Rect,
    colours: &still::DocumentColours,
) -> Vec<PsdButtonPicture> {
    sets.iter()
        .filter_map(|set| button_picture(set, canvas, colours))
        .collect()
}

fn button_picture(
    layer: &Layer,
    canvas: Rect,
    colours: &still::DocumentColours,
) -> Option<PsdButtonPicture> {
    let name = button_name(&layer.name)?;
    let rect = button_rect(layer, canvas)?;
    let mut set = layer.clone();
    hide_highlight_layer(&mut set);
    let frame_layer = find_thumbnail_layer(&set)
        .filter(|frame| frame.visible)
        .cloned();
    hide_thumbnail_layer(&mut set);
    let picture = colours.shown(crop_buffer(&render_layer(&set, canvas), rect)?);
    let frame = frame_layer.and_then(|frame| {
        let area = thumbnail_bbox(layer, canvas)?;
        Some((
            rect_array(area)?,
            colours.shown(crop_buffer(&render_layer(&frame, canvas), area)?),
        ))
    });
    Some(PsdButtonPicture {
        layer_id: layer.psd_id,
        name,
        bounds: rect_array(rect)?,
        picture,
        frame,
    })
}

/// `rect` (canvas-relative) as x, y, width, height.
fn rect_array(rect: Rect) -> Option<[u32; 4]> {
    Some([
        u32::try_from(rect.x0).ok()?,
        u32::try_from(rect.y0).ok()?,
        rect_width_u32(rect)?,
        rect_height_u32(rect)?,
    ])
}

/// The part `rect` (canvas-relative) of a rendered canvas-sized buffer.
fn crop_buffer(buffer: &Buffer, rect: Rect) -> Option<Image8> {
    let image = buffer.to_rgba8();
    let [x, y, width, height] = rect_array(rect)?;
    let stride = usize::try_from(image.width).ok()?.checked_mul(4)?;
    let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
    let row_bytes = usize::try_from(width).ok()?.checked_mul(4)?;
    let mut rgba = Vec::with_capacity(row_bytes.checked_mul(usize::try_from(height).ok()?)?);
    for row in 0..usize::try_from(height).ok()? {
        let start = y
            .checked_add(row)?
            .checked_mul(stride)?
            .checked_add(x.checked_mul(4)?)?;
        rgba.extend_from_slice(image.pixels.get(start..start.checked_add(row_bytes)?)?);
    }
    Some(Image8 {
        width,
        height,
        rgba,
    })
}

/// Hides the first `(%)` layer of a button set (its video frame, drawn on its own).
fn hide_thumbnail_layer(layer: &mut Layer) -> bool {
    let LayerContent::Group(group) = &mut layer.content else {
        return false;
    };
    for child in &mut group.children {
        if is_thumbnail_name(&child.name) {
            child.visible = false;
            return true;
        }
        if hide_thumbnail_layer(child) {
            return true;
        }
    }
    false
}

/// `message` about the picture file at `path`.
fn of_file(path: &Path, message: impl Into<String>) -> PhotoError {
    PhotoError::Io {
        path: path.display().to_string(),
        message: message.into(),
    }
}

/// The picture file at `path` led its reader to a panic.
fn damaged(path: &Path) -> PhotoError {
    of_file(path, "the picture is damaged and cannot be read")
}

/// What `read` made of the picture file at `path`. M6.998: a reader that a damaged file leads to a panic is an error that
/// names the file, not the end of the program.
fn guarded<T>(path: &Path, read: impl FnOnce() -> Result<T, PhotoError>) -> Result<T, PhotoError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read))
        .unwrap_or_else(|_| Err(damaged(path)))
}

/// The document at `path`, read once while the file stays as it is (M6.693, [`doc_cache`]), shared.
///
/// M6.694: on a thread that does not wait for reads ([`NoWait`]: the window's pass), a document not read yet is
/// not read here: its read starts on a thread of its own ([`prefetch`]) and the caller hears that it is still being
/// read (the pass is drawn again when it is). M6.775: one that is let go each time it is read (the pass needs more
/// documents than are kept) is read here after all.
fn load_shared(path: &Path) -> Result<std::sync::Arc<doc_cache::Loaded>, PhotoError> {
    if svg::is_svg(path) {
        return Err(of_file(path, "a drawing (SVG) has no layers"));
    }
    if NO_WAIT.with(std::cell::Cell::get)
        && !doc_cache::is_ready(path)
        && !doc_cache::keeps_going(path)
    {
        prefetch(path);
        MISSES.with(|misses| misses.set(misses.get().wrapping_add(1)));
        return Err(PhotoError::Invalid(format!(
            "{}: still being read",
            path.display()
        )));
    }
    let read = || {
        // M6.998: a picture larger than is taken is found out by its header. It was read whole first: 3.5 GB of memory
        // and 18 seconds for a PNG of 2.6 MB that says it has 30,000 x 30,000 pixels.
        if let Some((width, height)) = still::size_in_header(path)
            && width.max(height) > MAX_DIMENSION
        {
            return read_large(path, (width, height));
        }
        // M6.1045: and a photo of many pixels is made smaller, to no less than half as much again as a menu shows: one of 48
        // megapixels took 1.3 GB of memory, as a document of four numbers a pixel.
        if let Some(picture) =
            reduced::reduced_picture(path, LARGE_PICTURE, |_| Some(reduced::MENU_DETAIL))
        {
            let mut loaded = one_picture(path, picture.image)?;
            loaded.size = Some(picture.size);
            return Ok(loaded);
        }
        // M6.797: a photo whose colours are not sRGB's, and a HEIC or AVIF picture.
        if let Some(still) = own_still(path)
            && still != OwnStill::Layered
        {
            match still.read(path) {
                Ok(image) => return one_picture(path, image),
                Err(error) if matches!(still, OwnStill::Heic | OwnStill::Avif) => {
                    return Err(error);
                }
                // What cannot be decoded here is read as it was before.
                Err(_) => {}
            }
        }
        // M6.1049: a PNG stored turned or mirrored is upright.
        if still::is_turned_png(path)
            && let Ok(picture) = reduced::read(path, 1)
        {
            return one_picture(path, picture.image);
        }
        let bytes = read_bytes(path)?;
        refuse_a_lying_jpeg(path, &bytes)?;
        let name = file_name(path);
        let started = std::time::Instant::now();
        if let Some(delay) = test_read_delay(path) {
            std::thread::sleep(delay);
        }
        let imported = photocraft_io::import(name, &bytes);
        note_read(started.elapsed());
        let imported = imported.map_err(|error| PhotoError::Io {
            path: path.display().to_string(),
            message: error.to_string(),
        })?;
        let canvas = canvas_rect(&imported.document)?;
        Ok(doc_cache::Loaded {
            doc: imported.document,
            canvas,
            size: None,
        })
    };
    doc_cache::load(path, || guarded(path, read))
}

/// The picture file at `path`, whose sides are `size` (as they are stored) and the longer one longer than
/// [`MAX_DIMENSION`], made smaller while it is read (M6.1045: a panorama or a large scan was refused). A layered document
/// of that size is still refused.
fn read_large(path: &Path, size: (u32, u32)) -> Result<doc_cache::Loaded, PhotoError> {
    let (width, height) = size;
    let header = still::Header::of(path);
    if header.kind == still::Kind::Document {
        return Err(of_file(
            path,
            format!(
                "a document of {width} x {height} pixels is too large (at most {MAX_DIMENSION} each way)"
            ),
        ));
    }
    let picture = reduced::read(path, reduced::step_for_menus(header.upright(size)))?;
    let mut loaded = one_picture(path, picture.image)?;
    loaded.size = Some(picture.size);
    Ok(loaded)
}

/// The picture `image` of the file at `path` as a document of one layer, made smaller when it is larger than one may be.
fn one_picture(path: &Path, image: Image8) -> Result<doc_cache::Loaded, PhotoError> {
    let size = (image.width, image.height);
    let image = reduced::for_menus(image)
        .ok_or_else(|| PhotoError::Invalid("invalid image size".to_owned()))?;
    let doc = write::one_layer(file_name(path), image)?;
    let canvas = canvas_rect(&doc)?;
    Ok(doc_cache::Loaded {
        doc,
        canvas,
        size: Some(size),
    })
}

thread_local! {
    /// M6.694: this thread does not wait for a document to be read ([`NoWait`]).
    static NO_WAIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// M6.694: how many reads on this thread found their document still being read ([`misses`]).
    static MISSES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// M6.694: the files being read on threads of their own ([`prefetch`]).
fn reading() -> &'static std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>> {
    static READING: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>>,
    > = std::sync::OnceLock::new();
    READING.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

/// A test's delay of the reads of the files whose path has a mark in it ([`slow_reads_for_tests`]).
fn test_read_delays() -> &'static std::sync::Mutex<Vec<(String, std::time::Duration)>> {
    static DELAYS: std::sync::OnceLock<std::sync::Mutex<Vec<(String, std::time::Duration)>>> =
        std::sync::OnceLock::new();
    DELAYS.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

/// The delay a test asked for the read of `path`, if any.
fn test_read_delay(path: &Path) -> Option<std::time::Duration> {
    let text = path.to_string_lossy();
    test_read_delays()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|(mark, _)| text.contains(mark.as_str()))
        .map(|(_, delay)| *delay)
}

/// The files waiting to be read ahead, and the threads reading them ([`prefetch`]).
#[derive(Default)]
struct Ahead {
    waiting: std::collections::VecDeque<std::path::PathBuf>,
    readers: usize,
}

/// The most files read ahead at once. M6.1046: there was no limit, and a menu or an import of a hundred photos had a hundred
/// of them in memory.
const MOST_READERS: usize = 3;

fn ahead() -> std::sync::MutexGuard<'static, Ahead> {
    static AHEAD: std::sync::OnceLock<std::sync::Mutex<Ahead>> = std::sync::OnceLock::new();
    AHEAD
        .get_or_init(std::sync::Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// M6.694: starts reading the document at `path` on a thread of its own, unless it is read (and the file is as it
/// was) or being read: PhotoCraft's reader takes seconds on a busy machine (photocraft#19880), and the window should
/// not wait for it. What is read is kept as [`load_image`] and the others keep it (M6.693). [`MOST_READERS`] are read at
/// once, the others in the order they were asked for.
pub fn prefetch(path: &Path) {
    if doc_cache::is_ready(path) {
        return;
    }
    let path = path.to_path_buf();
    {
        let mut reading = reading()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !reading.insert(path.clone()) {
            return;
        }
    }
    {
        let mut ahead = ahead();
        ahead.waiting.push_back(path);
        if ahead.readers >= MOST_READERS {
            return;
        }
        ahead.readers = ahead.readers.saturating_add(1);
    }
    let spawned = std::thread::Builder::new()
        .name("disccraft-photo-read".to_owned())
        .spawn(read_ahead);
    if spawned.is_err() {
        // Without a thread it is read when it is asked for again.
        let mut ahead = ahead();
        ahead.readers = ahead.readers.saturating_sub(1);
        if ahead.readers == 0 {
            let mut reading = reading()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for path in ahead.waiting.drain(..) {
                reading.remove(&path);
            }
        }
    }
}

/// Reads the files that wait, one after another, until none does.
fn read_ahead() {
    loop {
        let path = {
            let mut ahead = ahead();
            let Some(path) = ahead.waiting.pop_front() else {
                ahead.readers = ahead.readers.saturating_sub(1);
                return;
            };
            path
        };
        let _turn = Turn::to_read(&path);
        // This thread waits for the read: it is the one that reads.
        let _ = std::panic::catch_unwind(|| load_shared(&path));
        reading()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&path);
    }
}

/// M6.694: whether the document at `path` is read and its file is as it was: a reader asked for it now does not read
/// the file.
pub fn is_read(path: &Path) -> bool {
    doc_cache::is_ready(path)
}

/// M6.694: whether the document at `path` is being read on a thread of its own ([`prefetch`]).
pub fn is_reading(path: &Path) -> bool {
    reading()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(path)
}

/// M6.694: whether any document is being read on a thread of its own.
pub fn any_reading() -> bool {
    !reading()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_empty()
}

/// M6.694: how many reads on this thread so far found their document still being read: a caller compares the count
/// before and after what it asked for to tell a picture that is not there yet from one that failed.
pub fn misses() -> u64 {
    MISSES.with(std::cell::Cell::get)
}

/// Whether the readers on this thread wait for what they read (no [`NoWait`] says otherwise).
pub fn waits() -> bool {
    !NO_WAIT.with(std::cell::Cell::get)
}

/// M6.694: while it lives, the readers on this thread do not wait for a document that is not read yet (`on`): they
/// start its read on a thread of its own and fail with "still being read" ([`misses`] counts it). The window's
/// pass holds one; a command it runs holds one that waits again (`on` false), so the command reads what it needs.
#[must_use = "the thread's way of reading goes back when this is dropped"]
pub struct NoWait {
    before: bool,
}

impl NoWait {
    /// This thread's readers do not wait (`on`) or do (`!on`) until this is dropped.
    pub fn begin(on: bool) -> Self {
        Self {
            before: NO_WAIT.with(|no_wait| no_wait.replace(on)),
        }
    }
}

impl Drop for NoWait {
    fn drop(&mut self) {
        NO_WAIT.with(|no_wait| no_wait.set(self.before));
    }
}

/// M6.694, for tests: the reads of the files whose path has `mark` in it take `delay` longer (a busy machine's
/// PhotoCraft); a zero delay ends it. Other files (other tests' running beside) read as before.
#[doc(hidden)]
pub fn slow_reads_for_tests(mark: &str, delay: std::time::Duration) {
    let mut delays = test_read_delays()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    delays.retain(|(known, _)| known != mark);
    if !delay.is_zero() {
        delays.push((mark.to_owned(), delay));
    }
}

/// M6.775, for tests: the documents read whose path has `mark` in it are let go, as when others took their place.
#[doc(hidden)]
pub fn let_go_for_tests(mark: &str) {
    doc_cache::let_go_of(mark);
}

/// The document at `path` as [`load_shared`] reads it, a copy of its own to change.
fn load_document(path: &Path) -> Result<(Document, Rect), PhotoError> {
    let loaded = load_shared(path)?;
    Ok((loaded.doc.clone(), loaded.canvas))
}

/// How many layered documents (PSD, PSB, PhotoCraft) PhotoCraft has read in this process, and how long it took them.
static READS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static READ_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn note_read(took: std::time::Duration) {
    use std::sync::atomic::Ordering;
    READS.fetch_add(1, Ordering::Relaxed);
    READ_NANOS.fetch_add(
        u64::try_from(took.as_nanos()).unwrap_or(u64::MAX),
        Ordering::Relaxed,
    );
}

/// M6.693: how many layered documents PhotoCraft has read (parsed) in this process so far, and the time they took
/// (each read starts some 30 threads of PhotoCraft's: seconds on a busy machine).
pub fn document_reads() -> (u64, std::time::Duration) {
    use std::sync::atomic::Ordering;
    (
        READS.load(Ordering::Relaxed),
        std::time::Duration::from_nanos(READ_NANOS.load(Ordering::Relaxed)),
    )
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, PhotoError> {
    let display = path.display().to_string();

    let metadata = std::fs::metadata(path).map_err(|error| PhotoError::Io {
        path: display.clone(),
        message: error.to_string(),
    })?;

    if metadata.len() > MAX_FILE_BYTES {
        return Err(PhotoError::Invalid(format!("{display}: file too large")));
    }

    std::fs::read(path).map_err(|error| PhotoError::Io {
        path: display,
        message: error.to_string(),
    })
}

/// Refuses the JPEG `bytes` when a frame header in it, wherever it is, says more pixels than are read whole (M6.1078).
/// [`still::size_in_header`] knows the one before the data. In a damaged file there may be none, or a second one:
/// PhotoCraft's reader went by that, and a file of some kilobytes took 13 gigabytes.
///
/// (ITU-T T.81 B.2.2: the marker, the length of 8 bytes and 3 for each component, the precision, the height, the width,
/// the number of components. In the picture's data no such marker can be, B.1.1.5.)
fn refuse_a_lying_jpeg(path: &Path, bytes: &[u8]) -> Result<(), PhotoError> {
    let says_too_much = |header: &[u8]| {
        let &[0xff, marker, 0, length, _, h0, h1, w0, w1, count] = header else {
            return false;
        };
        let (height, width) = (u16::from_be_bytes([h0, h1]), u16::from_be_bytes([w0, w1]));
        matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf)
            && matches!(count, 1..=4)
            && length == 8 + 3 * count
            && u64::from(width) * u64::from(height) > reduced::MOST_WHOLE
    };
    if bytes.starts_with(&[0xff, 0xd8]) && bytes.windows(10).any(says_too_much) {
        return Err(damaged(path));
    }
    Ok(())
}

fn file_name(path: &Path) -> &str {
    match path.file_name().and_then(|name| name.to_str()) {
        Some(name) => name,
        None => "document.psd",
    }
}

fn canvas_rect(doc: &Document) -> Result<Rect, PhotoError> {
    let rect = doc.bounds();

    let width = rect_width_u32(rect)
        .ok_or_else(|| PhotoError::Invalid("invalid canvas width".to_string()))?;
    let height = rect_height_u32(rect)
        .ok_or_else(|| PhotoError::Invalid("invalid canvas height".to_string()))?;

    if width == 0 || width > MAX_DIMENSION || height == 0 || height > MAX_DIMENSION {
        return Err(PhotoError::Invalid(format!(
            "canvas size {width}x{height} out of range"
        )));
    }

    Ok(rect)
}

fn image_from_rgba8(image: Rgba8Image) -> Result<Image8, PhotoError> {
    let width = usize::try_from(image.width)
        .map_err(|_| PhotoError::Invalid("bad image width".to_string()))?;
    let height = usize::try_from(image.height)
        .map_err(|_| PhotoError::Invalid("bad image height".to_string()))?;

    let expected = width
        .checked_mul(height)
        .and_then(|area| area.checked_mul(4))
        .ok_or_else(|| PhotoError::Invalid("image size overflow".to_string()))?;

    if image.pixels.len() != expected {
        return Err(PhotoError::Invalid("bad image pixel count".to_string()));
    }

    Ok(Image8 {
        width: image.width,
        height: image.height,
        rgba: image.pixels,
    })
}

fn validate_image_size(image: &Image8, canvas: Rect) -> Result<(), PhotoError> {
    let width = rect_width_u32(canvas)
        .ok_or_else(|| PhotoError::Invalid("invalid canvas width".to_string()))?;
    let height = rect_height_u32(canvas)
        .ok_or_else(|| PhotoError::Invalid("invalid canvas height".to_string()))?;

    if image.width != width || image.height != height {
        return Err(PhotoError::Invalid("rendered size mismatch".to_string()));
    }

    Ok(())
}

fn render_background(doc: &Document, canvas: Rect) -> Result<Image8, PhotoError> {
    let mut doc = doc.clone();
    hide_highlights_in_layers(&mut doc.layers);

    let image = image_from_rgba8(flatten(&doc).to_rgba8())?;
    validate_image_size(&image, canvas)?;
    Ok(still::DocumentColours::of(&doc).shown(image))
}

/// The `(+)` groups in `layers` and the groups under them, bottom to top; `skip_pages`: not inside `(#)` groups
/// (a paged menu's top level, whose pages have buttons of their own). Never inside a hidden `(#)` group, which is no
/// page.
fn collect_button_layers(layers: &[Layer], skip_pages: bool) -> Vec<Layer> {
    let mut out = Vec::new();

    // Bottom to top (the document keeps its layers that way), as Encore numbers the buttons.
    for layer in layers {
        if let LayerContent::Group(group) = &layer.content {
            if is_button_name(&layer.name) {
                out.push(layer.clone());
            } else if !(is_page_name(&layer.name) && (skip_pages || !layer.visible)) {
                out.extend(collect_button_layers(&group.children, false));
            }
        }
    }

    out
}

fn collect_highlight_layers(layer: &Layer) -> Vec<Layer> {
    let mut out = Vec::new();

    if let LayerContent::Group(group) = &layer.content {
        for child in &group.children {
            collect_highlight_from_layer(child, &mut out);
        }
    }

    out
}

fn collect_highlight_from_layer(layer: &Layer, out: &mut Vec<Layer>) {
    if is_highlight_name(&layer.name) {
        out.push(layer.clone());
        return;
    }

    if let LayerContent::Group(group) = &layer.content {
        for child in &group.children {
            collect_highlight_from_layer(child, out);
        }
    }
}

/// Hides every layer that is not in a button's set; a group that is no button stays, showing only the button sets
/// inside it.
fn hide_all_but_buttons(layers: &mut [Layer]) {
    for layer in layers {
        if is_button_name(&layer.name) {
            continue;
        }
        match &mut layer.content {
            LayerContent::Group(group) => hide_all_but_buttons(&mut group.children),
            _ => layer.visible = false,
        }
    }
}

fn hide_highlights_in_layers(layers: &mut [Layer]) {
    for layer in layers {
        hide_highlight_layer(layer);
    }
}

fn hide_highlight_layer(layer: &mut Layer) {
    if is_highlight_name(&layer.name) {
        layer.visible = false;
    }

    if let LayerContent::Group(group) = &mut layer.content {
        hide_highlights_in_layers(&mut group.children);
    }
}

fn force_visible(layer: &mut Layer) {
    layer.visible = true;

    if let LayerContent::Group(group) = &mut layer.content {
        for child in &mut group.children {
            force_visible(child);
        }
    }
}

/// The artwork of each button (`(+)` group) of the Encore-style menu PSD at `path`, in the order
/// [`load_psd_menu`] gives the buttons: the button's place on the canvas (x, y, width, height), and the shape of
/// what its set shows without its `(=n)` highlight layers — colour 1 where the artwork is half opaque or more.
/// `None` for a button that shows nothing of its own. Encore's Create Subpicture makes a `(=1)` layer of this.
///
/// # Errors
///
/// When the file cannot be read as a PSD.
pub fn psd_button_artwork(path: &Path) -> Result<PsdArtwork, PhotoError> {
    let loaded = load_shared(path)?;
    let (doc, canvas) = (&loaded.doc, loaded.canvas);
    let size = rect_width_u32(canvas)
        .zip(rect_height_u32(canvas))
        .ok_or_else(|| PhotoError::Invalid("invalid canvas size".to_string()))?;
    let mut out = Vec::new();
    // As load_psd_menu numbers them: with pages, the first page's.
    let paged = doc.layers.iter().any(is_page_group);
    for layer in collect_button_layers(&doc.layers, paged) {
        let Some(button) = build_button(layer.clone(), canvas) else {
            continue;
        };
        let place = [button.x, button.y, button.width, button.height];
        let name = button.name.clone();
        let rect = Rect {
            x0: i32::try_from(button.x).unwrap_or(i32::MAX),
            y0: i32::try_from(button.y).unwrap_or(i32::MAX),
            x1: i32::try_from(button.x.saturating_add(button.width)).unwrap_or(i32::MAX),
            y1: i32::try_from(button.y.saturating_add(button.height)).unwrap_or(i32::MAX),
        };
        // What the set shows: its layers as they are, the highlight layers and the thumbnail's place left out.
        let mut shown = layer;
        hide_highlight_layer(&mut shown);
        let buffer = render_layer(&shown, canvas);
        let artwork = crop_buffer_to_image(&buffer, rect, canvas).and_then(|image| {
            let values: Vec<u8> = image
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| u8::from(pixel[3] >= 128))
                .collect();
            let drawn = values.iter().any(|value| *value != 0);
            drawn.then_some(PsdSubpicture {
                width: button.width,
                height: button.height,
                values,
                colors: [None; 3],
                layers: Default::default(),
            })
        });
        out.push(PsdButtonArtwork {
            place,
            name,
            artwork,
        });
    }
    Ok(PsdArtwork { size, buttons: out })
}

/// The artwork of a menu PSD's buttons ([`psd_button_artwork`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdArtwork {
    /// The canvas: width and height in pixels.
    pub size: (u32, u32),
    /// Each button: its place, name and artwork.
    pub buttons: Vec<PsdButtonArtwork>,
}

/// One button of [`PsdArtwork`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdButtonArtwork {
    /// Its place on the canvas (x, y, width, height).
    pub place: [u32; 4],
    /// Its name (the `(+)` group's, as [`load_psd_menu`] names the button).
    pub name: String,
    /// The shape of its artwork over that place; `None` when it shows nothing of its own.
    pub artwork: Option<PsdSubpicture>,
}

fn build_button(layer: Layer, canvas: Rect) -> Option<PsdButton> {
    let name = button_name(&layer.name)?;

    let highlights = collect_highlight_layers(&layer);
    let highlight_buffers = render_highlight_buffers(&highlights, canvas);
    let highlight_bbox = highlight_bbox(&highlight_buffers, canvas);
    let rect = covered(button_bbox(&layer, canvas), highlight_bbox)?;
    let highlight = build_highlight_image(&highlight_buffers, highlight_bbox, rect, canvas);
    let subpicture = build_subpicture(&highlights, rect, canvas);
    let thumbnail = thumbnail_bbox(&layer, canvas).and_then(|area| {
        Some([
            u32::try_from(area.x0).ok()?,
            u32::try_from(area.y0).ok()?,
            rect_width_u32(area)?,
            rect_height_u32(area)?,
        ])
    });

    Some(PsdButton {
        kind: button_kind(&layer.name),
        layer_id: layer.psd_id,
        name,
        x: u32::try_from(rect.x0).ok()?,
        y: u32::try_from(rect.y0).ok()?,
        width: rect_width_u32(rect)?,
        height: rect_height_u32(rect)?,
        highlight,
        thumbnail,
        subpicture,
    })
}

/// Like Encore, the button covers its whole layer set: its layers, hidden ones too, and the highlight layers.
fn covered(set: Option<Rect>, highlights: Option<Rect>) -> Option<Rect> {
    match (set, highlights) {
        (Some(a), Some(b)) => union_bbox(&[a, b]),
        (a, b) => a.or(b),
    }
}

/// The place a button set's button covers on the canvas, as [`build_button`] takes it.
fn button_rect(layer: &Layer, canvas: Rect) -> Option<Rect> {
    let highlights = collect_highlight_layers(layer);
    let highlight = highlight_bbox(&render_highlight_buffers(&highlights, canvas), canvas);
    covered(button_bbox(layer, canvas), highlight)
}

/// The button's subpicture over `rect`: each `(=n)` layer, bottom to top, marks the pixels it draws half opaque
/// or more with `n` (the top layer wins where they overlap, as Encore flattens them). `None` when nothing is drawn.
fn build_subpicture(layers: &[Layer], rect: Rect, canvas: Rect) -> Option<PsdSubpicture> {
    let width = rect_width_u32(rect)?;
    let height = rect_height_u32(rect)?;
    let len = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?;
    let mut values = vec![0_u8; len];
    let mut colors = [None; 3];
    let mut own: [Option<Vec<u8>>; 3] = Default::default();
    for layer in layers {
        let Some(value) = highlight_value(&layer.name) else {
            continue;
        };
        let mut clone = layer.clone();
        force_visible(&mut clone);
        let buffer = render_layer(&clone, canvas);
        let Some(image) = crop_buffer_to_image(&buffer, rect, canvas) else {
            continue;
        };
        let pixels = image.rgba.as_chunks::<4>().0;
        for (slot, pixel) in values.iter_mut().zip(pixels) {
            if pixel[3] >= 128 {
                *slot = value;
            }
        }
        if let Some(layer) = own.get_mut(usize::from(value - 1)) {
            match layer {
                Some(below) => lay_over(below, &image.rgba),
                None => *layer = Some(image.rgba.clone()),
            }
        }
        // Encore takes a layer's colour from its last opaque pixel (M6.336: a gradient left to right gives the
        // rightmost colour, top to bottom the lowest).
        if let Some(color) = colors.get_mut(usize::from(value - 1))
            && color.is_none()
        {
            *color = pixels
                .iter()
                .rfind(|pixel| pixel[3] == u8::MAX)
                .or_else(|| pixels.iter().rfind(|pixel| pixel[3] >= 128))
                .map(|pixel| [pixel[0], pixel[1], pixel[2]]);
        }
    }
    values
        .iter()
        .any(|value| *value != 0)
        .then_some(PsdSubpicture {
            width,
            height,
            values,
            colors,
            layers: own.map(|layer| layer.filter(|rgba| rgba_has_alpha(rgba))),
        })
}

/// Lays straight-alpha RGBA `top` over `below` (the same size), as one layer over another.
fn lay_over(below: &mut [u8], top: &[u8]) {
    for (under, over) in below
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(top.as_chunks::<4>().0)
    {
        let (top_alpha, under_alpha) = (u32::from(over[3]), u32::from(under[3]));
        if top_alpha == 0 {
            continue;
        }
        // The alpha of the two together, times 255.
        let alpha = top_alpha * 255 + under_alpha * (255 - top_alpha);
        for channel in 0..3 {
            let mixed = u32::from(over[channel]) * top_alpha * 255
                + u32::from(under[channel]) * under_alpha * (255 - top_alpha);
            under[channel] = u8::try_from((mixed + alpha / 2) / alpha.max(1)).unwrap_or(u8::MAX);
        }
        under[3] = u8::try_from((alpha + 127) / 255).unwrap_or(u8::MAX);
    }
}

/// What the first `(%)` layer of a button set covers (shown or not: it is where the video goes).
fn thumbnail_bbox(layer: &Layer, canvas: Rect) -> Option<Rect> {
    let mut found = find_thumbnail_layer(layer)?.clone();
    force_visible(&mut found);
    let buffer = render_layer(&found, canvas);
    alpha_bbox(&buffer, canvas)
}

fn find_thumbnail_layer(layer: &Layer) -> Option<&Layer> {
    let LayerContent::Group(group) = &layer.content else {
        return None;
    };
    group.children.iter().find_map(|child| {
        if is_thumbnail_name(&child.name) {
            Some(child)
        } else {
            find_thumbnail_layer(child)
        }
    })
}

/// Where a button set's layers draw, hidden ones too (Encore's button covers a hidden text layer of its set, GitHub
/// issue #13), its highlight layers left out.
fn button_bbox(layer: &Layer, canvas: Rect) -> Option<Rect> {
    let mut all = layer.clone();
    force_visible(&mut all);
    hide_highlight_layer(&mut all);

    let buffer = render_layer(&all, canvas);
    alpha_bbox(&buffer, canvas)
}

fn render_highlight_buffers(layers: &[Layer], canvas: Rect) -> Vec<Buffer> {
    let mut out = Vec::new();

    for layer in layers {
        let mut clone = layer.clone();
        force_visible(&mut clone);

        let buffer = render_layer(&clone, canvas);
        if alpha_bbox(&buffer, canvas).is_some() {
            out.push(buffer);
        }
    }

    out
}

fn highlight_bbox(buffers: &[Buffer], canvas: Rect) -> Option<Rect> {
    let mut bboxes = Vec::new();

    for buffer in buffers {
        if let Some(bbox) = alpha_bbox(buffer, canvas) {
            bboxes.push(bbox);
        }
    }

    union_bbox(&bboxes)
}

fn build_highlight_image(
    buffers: &[Buffer],
    bbox: Option<Rect>,
    rect: Rect,
    canvas: Rect,
) -> Option<Image8> {
    let bbox = bbox?;

    let abs_bbox = relative_to_absolute(bbox, canvas)?;
    let abs_rect = relative_to_absolute(rect, canvas)?;
    intersect_rect(abs_bbox, abs_rect)?;

    let combined = combine_highlight_buffers(buffers, bbox, canvas)?;
    let image = crop_buffer_to_image(&combined, rect, canvas)?;

    if rgba_has_alpha(&image.rgba) {
        Some(image)
    } else {
        None
    }
}

fn combine_highlight_buffers(buffers: &[Buffer], union: Rect, canvas: Rect) -> Option<Buffer> {
    let rect = relative_to_absolute(union, canvas)?;
    let width = rect_width_usize(rect)?;
    let height = rect_height_usize(rect)?;
    let len = width.checked_mul(height)?;

    if len == 0 {
        return None;
    }

    let mut px = vec![[0.0_f32; 4]; len];

    for buffer in buffers {
        merge_buffer_into(&mut px, rect, buffer);
    }

    Some(Buffer { rect, px })
}

fn merge_buffer_into(dst: &mut [[f32; 4]], dst_rect: Rect, src: &Buffer) {
    let Some(width) = rect_width_usize(src.rect) else {
        return;
    };

    if width == 0 {
        return;
    }

    for (row_idx, row) in src.px.chunks_exact(width).enumerate() {
        merge_row_into(dst, dst_rect, src.rect, row_idx, row);
    }
}

fn merge_row_into(
    dst: &mut [[f32; 4]],
    dst_rect: Rect,
    src_rect: Rect,
    row_idx: usize,
    row: &[[f32; 4]],
) {
    for (col_idx, pixel) in row.iter().enumerate() {
        merge_pixel_into(dst, dst_rect, src_rect, row_idx, col_idx, *pixel);
    }
}

fn merge_pixel_into(
    dst: &mut [[f32; 4]],
    dst_rect: Rect,
    src_rect: Rect,
    row_idx: usize,
    col_idx: usize,
    pixel: [f32; 4],
) {
    let [r, g, b, a] = pixel;
    if !a.is_finite() || a <= 0.0 {
        return;
    }

    let Some(x) = col_x(src_rect, col_idx) else {
        return;
    };
    let Some(y) = row_y(src_rect, row_idx) else {
        return;
    };
    let Some(index) = target_index(dst_rect, x, y) else {
        return;
    };

    if let Some(dst_px) = dst.get_mut(index)
        && should_replace(*dst_px, a)
    {
        *dst_px = [r, g, b, a];
    }
}

fn target_index(rect: Rect, x: i64, y: i64) -> Option<usize> {
    if x < i64::from(rect.x0)
        || x >= i64::from(rect.x1)
        || y < i64::from(rect.y0)
        || y >= i64::from(rect.y1)
    {
        return None;
    }

    let dx = usize::try_from(x - i64::from(rect.x0)).ok()?;
    let dy = usize::try_from(y - i64::from(rect.y0)).ok()?;
    let width = rect_width_usize(rect)?;

    dy.checked_mul(width)?.checked_add(dx)
}

fn should_replace(current: [f32; 4], alpha: f32) -> bool {
    let [_, _, _, cur] = current;
    alpha >= cur
}

fn crop_buffer_to_image(buffer: &Buffer, target: Rect, canvas: Rect) -> Option<Image8> {
    let abs_target = relative_to_absolute(target, canvas)?;
    let width = rect_width_usize(abs_target)?;
    let height = rect_height_usize(abs_target)?;

    if width == 0 || height == 0 {
        return None;
    }

    let expected = width.checked_mul(height)?.checked_mul(4)?;
    let mut rgba = Vec::with_capacity(expected);

    let Some(inter) = intersect_rect(buffer.rect, abs_target) else {
        push_transparent(&mut rgba, expected);
        return image_from_rgba_vec(width, height, rgba);
    };

    let Some(src_w) = rect_width_usize(buffer.rect) else {
        push_transparent(&mut rgba, expected);
        return image_from_rgba_vec(width, height, rgba);
    };

    if src_w == 0 {
        push_transparent(&mut rgba, expected);
        return image_from_rgba_vec(width, height, rgba);
    }

    let top_pad = i32_diff_to_usize(inter.y0, abs_target.y0)?
        .checked_mul(width)?
        .checked_mul(4)?;
    push_transparent(&mut rgba, top_pad);

    let left_pad = i32_diff_to_usize(inter.x0, abs_target.x0)?;
    let right_pad = i32_diff_to_usize(abs_target.x1, inter.x1)?;
    let source_start = i32_diff_to_usize(inter.x0, buffer.rect.x0)?;
    let take = rect_width_usize(inter)?;

    for (row_idx, row) in buffer.px.chunks_exact(src_w).enumerate() {
        let Some(y) = row_y(buffer.rect, row_idx) else {
            continue;
        };

        if y < i64::from(inter.y0) {
            continue;
        }
        if y >= i64::from(inter.y1) {
            break;
        }

        append_cropped_row(&mut rgba, row, left_pad, source_start, take, right_pad);
    }

    let bottom_pad = i32_diff_to_usize(abs_target.y1, inter.y1)?
        .checked_mul(width)?
        .checked_mul(4)?;
    push_transparent(&mut rgba, bottom_pad);

    if rgba.len() != expected {
        return None;
    }

    image_from_rgba_vec(width, height, rgba)
}

fn append_cropped_row(
    rgba: &mut Vec<u8>,
    row: &[[f32; 4]],
    left_pad: usize,
    source_start: usize,
    take: usize,
    right_pad: usize,
) {
    push_transparent_pixels(rgba, left_pad);
    append_row(rgba, row, source_start, take);
    push_transparent_pixels(rgba, right_pad);
}

fn append_row(rgba: &mut Vec<u8>, row: &[[f32; 4]], x_start: usize, take: usize) {
    for pixel in row.iter().skip(x_start).take(take) {
        let [r, g, b, a] = *pixel;
        rgba.push(f32_to_u8(r));
        rgba.push(f32_to_u8(g));
        rgba.push(f32_to_u8(b));
        rgba.push(f32_to_u8(a));
    }
}

fn push_transparent_pixels(rgba: &mut Vec<u8>, pixels: usize) {
    if let Some(bytes) = pixels.checked_mul(4) {
        push_transparent(rgba, bytes);
    }
}

fn push_transparent(rgba: &mut Vec<u8>, bytes: usize) {
    rgba.extend(std::iter::repeat_n(0u8, bytes));
}

fn image_from_rgba_vec(width: usize, height: usize, rgba: Vec<u8>) -> Option<Image8> {
    Some(Image8 {
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
        rgba,
    })
}

fn rgba_has_alpha(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .any(|px| matches!(px, [_, _, _, a] if *a > 0))
}

fn f32_to_u8(value: f32) -> u8 {
    if !value.is_finite() {
        return 0;
    }

    let clamped = value.clamp(0.0, 1.0);
    let scaled = clamped * 255.0 + 0.5;

    if scaled <= 0.0 {
        0
    } else if scaled >= 255.0 {
        255
    } else {
        scaled as u8
    }
}

fn alpha_bbox(buffer: &Buffer, canvas: Rect) -> Option<Rect> {
    let width = rect_width_usize(buffer.rect)?;
    if width == 0 {
        return None;
    }

    let mut bbox = None;

    for (row_idx, row) in buffer.px.chunks_exact(width).enumerate() {
        let Some(y) = row_y(buffer.rect, row_idx) else {
            continue;
        };

        for (col_idx, pixel) in row.iter().enumerate() {
            if pixel_alpha_positive(pixel)
                && let Some(x) = col_x(buffer.rect, col_idx)
            {
                add_point(&mut bbox, x, y);
            }
        }
    }

    bbox.and_then(|bbox| bbox_to_relative(bbox, canvas))
}

fn pixel_alpha_positive(pixel: &[f32; 4]) -> bool {
    let [_, _, _, alpha] = *pixel;
    alpha.is_finite() && alpha > 0.0
}

#[derive(Clone, Copy)]
struct BBox {
    min_x: i64,
    min_y: i64,
    max_x: i64,
    max_y: i64,
}

impl BBox {
    fn new(x: i64, y: i64) -> Self {
        Self {
            min_x: x,
            min_y: y,
            max_x: x.saturating_add(1),
            max_y: y.saturating_add(1),
        }
    }

    fn extend(&mut self, x: i64, y: i64) {
        self.min_x = self.min_x.min(x);
        self.min_y = self.min_y.min(y);
        self.max_x = self.max_x.max(x.saturating_add(1));
        self.max_y = self.max_y.max(y.saturating_add(1));
    }
}

fn add_point(bbox: &mut Option<BBox>, x: i64, y: i64) {
    if let Some(bbox) = bbox {
        bbox.extend(x, y);
    } else {
        *bbox = Some(BBox::new(x, y));
    }
}

fn bbox_to_relative(bbox: BBox, canvas: Rect) -> Option<Rect> {
    let width = i64::from(rect_width_u32(canvas)?);
    let height = i64::from(rect_height_u32(canvas)?);

    let x0 = clamp_i64(bbox.min_x.checked_sub(i64::from(canvas.x0))?, 0, width);
    let y0 = clamp_i64(bbox.min_y.checked_sub(i64::from(canvas.y0))?, 0, height);
    let x1 = clamp_i64(bbox.max_x.checked_sub(i64::from(canvas.x0))?, 0, width);
    let y1 = clamp_i64(bbox.max_y.checked_sub(i64::from(canvas.y0))?, 0, height);

    if x1 <= x0 || y1 <= y0 {
        return None;
    }

    Some(Rect {
        x0: i32::try_from(x0).ok()?,
        y0: i32::try_from(y0).ok()?,
        x1: i32::try_from(x1).ok()?,
        y1: i32::try_from(y1).ok()?,
    })
}

fn union_bbox(rects: &[Rect]) -> Option<Rect> {
    let mut x0: Option<i32> = None;
    let mut y0: Option<i32> = None;
    let mut x1: Option<i32> = None;
    let mut y1: Option<i32> = None;

    for rect in rects {
        x0 = Some(x0.map_or(rect.x0, |v| v.min(rect.x0)));
        y0 = Some(y0.map_or(rect.y0, |v| v.min(rect.y0)));
        x1 = Some(x1.map_or(rect.x1, |v| v.max(rect.x1)));
        y1 = Some(y1.map_or(rect.y1, |v| v.max(rect.y1)));
    }

    Some(Rect {
        x0: x0?,
        y0: y0?,
        x1: x1?,
        y1: y1?,
    })
}

fn relative_to_absolute(rect: Rect, canvas: Rect) -> Option<Rect> {
    let x0 = canvas.x0.checked_add(rect.x0)?;
    let y0 = canvas.y0.checked_add(rect.y0)?;
    let x1 = canvas.x0.checked_add(rect.x1)?;
    let y1 = canvas.y0.checked_add(rect.y1)?;

    if x1 <= x0 || y1 <= y0 {
        return None;
    }

    Some(Rect { x0, y0, x1, y1 })
}

fn intersect_rect(a: Rect, b: Rect) -> Option<Rect> {
    let x0 = a.x0.max(b.x0);
    let y0 = a.y0.max(b.y0);
    let x1 = a.x1.min(b.x1);
    let y1 = a.y1.min(b.y1);

    if x0 < x1 && y0 < y1 {
        Some(Rect { x0, y0, x1, y1 })
    } else {
        None
    }
}

fn rect_width_u32(rect: Rect) -> Option<u32> {
    let width = rect.x1.checked_sub(rect.x0)?;
    u32::try_from(width).ok()
}

fn rect_height_u32(rect: Rect) -> Option<u32> {
    let height = rect.y1.checked_sub(rect.y0)?;
    u32::try_from(height).ok()
}

fn rect_width_usize(rect: Rect) -> Option<usize> {
    usize::try_from(rect_width_u32(rect)?).ok()
}

fn rect_height_usize(rect: Rect) -> Option<usize> {
    usize::try_from(rect_height_u32(rect)?).ok()
}

fn row_y(rect: Rect, row_idx: usize) -> Option<i64> {
    let row = i64::try_from(row_idx).ok()?;
    i64::from(rect.y0).checked_add(row)
}

fn col_x(rect: Rect, col_idx: usize) -> Option<i64> {
    let col = i64::try_from(col_idx).ok()?;
    i64::from(rect.x0).checked_add(col)
}

fn i32_diff_to_usize(a: i32, b: i32) -> Option<usize> {
    let diff = i64::from(a).checked_sub(i64::from(b))?;
    usize::try_from(diff).ok()
}

fn clamp_i64(value: i64, min: i64, max: i64) -> i64 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

fn is_button_name(name: &str) -> bool {
    BUTTON_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// Whether `name` is a menu page's layer group's (Encore's `(#) <name>`).
fn is_page_name(name: &str) -> bool {
    name.trim_start().starts_with(PAGE_PREFIX)
}

/// Whether `layer` is a menu page's layer group: a shown `(#)` group (Encore makes no page of a hidden one, GitHub
/// issue #13).
fn is_page_group(layer: &Layer) -> bool {
    matches!(layer.content, LayerContent::Group(_)) && is_page_name(&layer.name) && layer.visible
}

/// A page group's name after its `(#)`.
fn page_name(name: &str) -> Option<String> {
    name.trim_start()
        .strip_prefix(PAGE_PREFIX)
        .map(|rest| rest.trim().to_string())
}

fn button_name(name: &str) -> Option<String> {
    BUTTON_PREFIXES
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .map(|rest| rest.trim().to_string())
}

/// The kind a button's group name gives it (Encore's chapter index buttons, docs/encore-behavior.md 9.5b).
fn button_kind(name: &str) -> PsdButtonKind {
    if name.starts_with("(+#)") {
        PsdButtonKind::Chapter
    } else if name.starts_with("(+>)") {
        PsdButtonKind::Next
    } else if name.starts_with("(+<)") {
        PsdButtonKind::Previous
    } else {
        PsdButtonKind::Normal
    }
}

fn is_thumbnail_name(name: &str) -> bool {
    name.trim_start().starts_with("(%)")
}

fn is_highlight_name(name: &str) -> bool {
    highlight_value(name).is_some()
}

/// The colour number of a subpicture layer's name (`(=1)` to `(=3)`).
fn highlight_value(name: &str) -> Option<u8> {
    [1_u8, 2, 3]
        .into_iter()
        .find(|value| name.starts_with(&format!("(={value})")))
}

#[cfg(test)]
mod tests {
    use super::{
        PhotoError, PsdButtonKind, alpha_bbox, button_kind, button_name, combine_highlight_buffers,
        crop_buffer_to_image, is_highlight_name, is_psd, load_image,
    };
    use photocraft_compose::Buffer;
    use photocraft_geom::Rect;
    use std::path::Path;

    /// M6.694: a thread that does not wait ([`super::NoWait`]) is told at once that a document is still being read,
    /// the read goes on on a thread of its own, and once it is done the same reader has it without reading; a thread
    /// that waits reads as before.
    #[test]
    fn a_thread_that_does_not_wait_starts_the_read_and_hears_it_is_not_done() {
        #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
        let dir = disccraft_test_support::TempDir::new("photo-no-wait").unwrap();
        let path = dir.join("Slow.psd");
        let rgba = vec![200_u8; 32 * 24 * 4];
        super::write_layered_psd(
            &path,
            32,
            24,
            &[super::PsdLayer::Raster {
                name: "Back".to_owned(),
                rgba,
                visible: true,
            }],
        )
        .unwrap();
        super::slow_reads_for_tests("photo-no-wait", std::time::Duration::from_millis(400));
        let misses = super::misses();
        let missed = {
            let _no_wait = super::NoWait::begin(true);
            let first = load_image(&path);
            (first.is_err(), super::misses() == misses + 1)
        };
        super::slow_reads_for_tests("photo-no-wait", std::time::Duration::ZERO);
        // (One that had waited would have the picture.)
        assert_eq!(
            missed,
            (true, true),
            "the first ask is told it is being read"
        );
        assert!(super::is_reading(&path) || super::is_read(&path));
        let started = std::time::Instant::now();
        while !super::is_read(&path) {
            assert!(started.elapsed().as_secs() < 30, "the read ends");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (reads, _) = super::document_reads();
        let again = {
            let _no_wait = super::NoWait::begin(true);
            load_image(&path)
        };
        assert!(again.is_ok(), "read once done: {again:?}");
        assert_eq!(super::misses(), misses + 1, "no miss once read");
        assert_eq!(super::document_reads().0, reads, "and not read again");
        // A command's reads wait again inside the window's pass.
        let _no_wait = super::NoWait::begin(true);
        {
            let _wait = super::NoWait::begin(false);
            assert!(load_image(&path).is_ok());
        }
        assert!(
            super::NO_WAIT.with(std::cell::Cell::get),
            "the pass goes on not waiting"
        );
    }

    /// M6.1046: the files read ahead are read a few at a time, in the order they were asked for (each had a thread of its
    /// own, and a hundred photos were in memory at once).
    #[test]
    fn a_few_files_are_read_ahead_at_once() {
        #![allow(clippy::unwrap_used)]
        const MARK: &str = "photo-read-ahead";
        const EACH: std::time::Duration = std::time::Duration::from_millis(150);
        let dir = disccraft_test_support::TempDir::new(MARK).unwrap();
        let paths: Vec<_> = (0..8)
            .map(|index| {
                let path = dir.join(format!("{index}.psd"));
                let layer = super::PsdLayer::Raster {
                    name: "Back".to_owned(),
                    rgba: vec![200; 8 * 8 * 4],
                    visible: true,
                };
                super::write_layered_psd(&path, 8, 8, &[layer]).unwrap();
                path
            })
            .collect();
        super::slow_reads_for_tests(MARK, EACH);
        let asked = std::time::Instant::now();
        for path in &paths {
            super::prefetch(path);
            super::prefetch(path);
        }
        while paths.iter().any(|path| super::is_reading(path)) {
            assert!(asked.elapsed().as_secs() < 60, "the reads end");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let took = asked.elapsed();
        super::slow_reads_for_tests(MARK, std::time::Duration::ZERO);
        assert!(paths.iter().all(|path| super::is_read(path)));
        // Eight, three at once: three rounds.
        assert!(took >= EACH * 3, "{took:?}");
    }

    #[test]
    fn parses_button_names() {
        assert_eq!(button_name("(+) Play").as_deref(), Some("Play"));
        assert_eq!(button_name("(+)").as_deref(), Some(""));
        assert_eq!(button_name("(+)  Play  ").as_deref(), Some("Play"));
        assert_eq!(button_name("Play"), None);
        // The button sets of a chapter index Encore writes.
        assert_eq!(button_name("(+#) Chapter 1").as_deref(), Some("Chapter 1"));
        assert_eq!(button_name("(+#)Chapter 6").as_deref(), Some("Chapter 6"));
        assert_eq!(button_name("(+>) next 5").as_deref(), Some("next 5"));
        assert_eq!(button_name("(+<) Previous").as_deref(), Some("Previous"));
        assert_eq!(button_name("(+x) Other"), None);
        // And their kinds.
        assert_eq!(button_kind("(+) Play"), PsdButtonKind::Normal);
        assert_eq!(button_kind("(+#)Chapter 6"), PsdButtonKind::Chapter);
        assert_eq!(button_kind("(+>) next 5"), PsdButtonKind::Next);
        assert_eq!(button_kind("(+<) Previous"), PsdButtonKind::Previous);
    }

    #[test]
    fn parses_highlight_names() {
        assert!(is_highlight_name("(=1)"));
        assert!(is_highlight_name("(=2) foo"));
        assert!(is_highlight_name("(=3)bar"));
        assert!(!is_highlight_name("(=4)"));
        assert!(!is_highlight_name("(=1"));
    }

    #[test]
    fn detects_psd_paths() {
        assert!(is_psd(Path::new("menu.PSD")));
        assert!(is_psd(Path::new("menu.psb")));
        assert!(!is_psd(Path::new("menu.png")));
        assert!(!is_psd(Path::new("menu")));
    }

    #[test]
    fn missing_file_is_io_error() {
        let result = load_image(Path::new("definitely-missing-photo.psd"));
        assert!(matches!(result, Err(PhotoError::Io { .. })));
    }

    #[test]
    fn alpha_bbox_is_canvas_relative() {
        let canvas = Rect {
            x0: 10,
            y0: 20,
            x1: 13,
            y1: 23,
        };

        let mut px = vec![[0.0_f32; 4]; 9];
        px[5] = [1.0, 0.0, 0.0, 1.0];

        let buffer = Buffer { rect: canvas, px };
        let bbox = alpha_bbox(&buffer, canvas);

        assert!(bbox.is_some());
        if let Some(bbox) = bbox {
            assert_eq!(bbox.x0, 2);
            assert_eq!(bbox.y0, 1);
            assert_eq!(bbox.x1, 3);
            assert_eq!(bbox.y1, 2);
        }
    }

    #[test]
    fn crops_buffer_to_image() {
        let canvas = Rect {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 2,
        };

        let px = vec![
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0, 1.0],
        ];

        let buffer = Buffer { rect: canvas, px };
        let target = Rect {
            x0: 1,
            y0: 0,
            x1: 2,
            y1: 2,
        };

        let image = crop_buffer_to_image(&buffer, target, canvas);
        assert!(image.is_some());

        if let Some(image) = image {
            assert_eq!(image.width, 1);
            assert_eq!(image.height, 2);
            assert_eq!(image.rgba.len(), 8);
            assert_eq!(image.rgba[0], 0);
            assert_eq!(image.rgba[1], 255);
            assert_eq!(image.rgba[2], 0);
            assert_eq!(image.rgba[3], 255);
            // Row-major buffer: column x = 1 of row 1 is the white pixel.
            assert_eq!(image.rgba[4], 255);
            assert_eq!(image.rgba[5], 255);
            assert_eq!(image.rgba[6], 255);
            assert_eq!(image.rgba[7], 255);
        }
    }

    #[test]
    fn crop_pads_outside_source() {
        let canvas = Rect {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 2,
        };

        let source_rect = Rect {
            x0: 0,
            y0: 0,
            x1: 1,
            y1: 1,
        };

        let buffer = Buffer {
            rect: source_rect,
            px: vec![[1.0, 0.0, 0.0, 1.0]],
        };

        let target = Rect {
            x0: 0,
            y0: 0,
            x1: 2,
            y1: 2,
        };

        let image = crop_buffer_to_image(&buffer, target, canvas);
        assert!(image.is_some());

        if let Some(image) = image {
            assert_eq!(image.width, 2);
            assert_eq!(image.height, 2);
            assert_eq!(image.rgba.len(), 16);
            assert_eq!(image.rgba[0], 255);
            assert_eq!(image.rgba[3], 255);
            assert_eq!(image.rgba[4], 0);
            assert_eq!(image.rgba[7], 0);
            assert_eq!(image.rgba[8], 0);
            assert_eq!(image.rgba[11], 0);
        }
    }

    #[test]
    fn combines_highlights_top_opaque_wins() {
        let canvas = Rect {
            x0: 0,
            y0: 0,
            x1: 1,
            y1: 1,
        };

        let bottom = Buffer {
            rect: canvas,
            px: vec![[1.0, 0.0, 0.0, 1.0]],
        };
        let top = Buffer {
            rect: canvas,
            px: vec![[0.0, 0.0, 1.0, 1.0]],
        };

        let union = Rect {
            x0: 0,
            y0: 0,
            x1: 1,
            y1: 1,
        };

        let combined = combine_highlight_buffers(&[bottom, top], union, canvas);
        assert!(combined.is_some());

        if let Some(combined) = combined {
            assert_eq!(combined.px[0], [0.0, 0.0, 1.0, 1.0]);
        }
    }

    #[test]
    fn combines_highlights_max_alpha_wins() {
        let canvas = Rect {
            x0: 0,
            y0: 0,
            x1: 1,
            y1: 1,
        };

        let bottom = Buffer {
            rect: canvas,
            px: vec![[1.0, 0.0, 0.0, 1.0]],
        };
        let top = Buffer {
            rect: canvas,
            px: vec![[0.0, 0.0, 1.0, 0.5]],
        };

        let union = Rect {
            x0: 0,
            y0: 0,
            x1: 1,
            y1: 1,
        };

        let combined = combine_highlight_buffers(&[bottom, top], union, canvas);
        assert!(combined.is_some());

        if let Some(combined) = combined {
            assert_eq!(combined.px[0], [1.0, 0.0, 0.0, 1.0]);
        }
    }
}
