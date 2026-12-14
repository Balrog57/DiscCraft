//! Vector images: SVG drawings are rendered (with resvg, used unmodified) at the size they are shown at, so their
//! lines stay sharp on a menu background, a slide or a thumbnail instead of being scaled up from a small bitmap.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{self, fontdb, roxmltree};

use crate::{Image8, PhotoError};

/// Largest SVG file read (SVG is text; anything bigger is not a drawing).
const MAX_SVG_BYTES: u64 = 64 * 1024 * 1024;
/// Largest side an SVG is rendered at.
const MAX_SIDE: u32 = 8192;
/// The most pixels of one tile of a pattern in it (a pattern is drawn into a picture of its own first).
const MAX_TILE: f32 = 32_000_000.0;
/// The most shapes drawn.
const MAX_SHAPES: u32 = 1_000_000;
/// The deepest its elements are nested, one that another uses counted as inside it.
const MAX_DEPTH: u32 = 500;
/// The stack of the thread that draws, in bytes (only what is used of it is memory).
const STACK: usize = 128 << 20;
/// The most pixels of a picture in it: a phone's largest photographs are 108 million.
const MAX_PICTURE: f32 = 120_000_000.0;
/// The most steps the slow filters in it take (some seconds).
const MAX_FILTER_STEPS: f32 = 1e10;

/// Whether the path names an SVG drawing (`.svg`, case-insensitive).
pub fn is_svg(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"))
}

/// Renders an SVG stretched to exactly `width` x `height` (a menu background fills the frame the same way a
/// bitmap background does). Transparent parts stay transparent.
pub fn render_svg_fill(path: &Path, width: u32, height: u32) -> Result<Image8, PhotoError> {
    on_its_own_stack(path, || {
        let tree = load(path)?;
        let size = tree.size();
        let (width, height) = checked_size(path, width, height)?;
        let scale_x = width as f32 / size.width();
        let scale_y = height as f32 / size.height();
        render(
            path,
            &tree,
            width,
            height,
            Transform::from_scale(scale_x, scale_y),
        )
    })
}

/// Renders an SVG as large as fits in `max_width` x `max_height`, keeping its proportions (slides, thumbnails).
pub fn render_svg_fit(path: &Path, max_width: u32, max_height: u32) -> Result<Image8, PhotoError> {
    on_its_own_stack(path, || {
        let tree = load(path)?;
        let size = tree.size();
        let (max_width, max_height) = checked_size(path, max_width, max_height)?;
        let scale = (max_width as f32 / size.width()).min(max_height as f32 / size.height());
        if !scale.is_finite() || scale <= 0.0 {
            return Err(invalid(path, "the drawing has no size"));
        }
        // The products are at most the limits above, so the casts cannot overflow.
        let width = ((size.width() * scale).round() as u32).clamp(1, max_width);
        let height = ((size.height() * scale).round() as u32).clamp(1, max_height);
        render(
            path,
            &tree,
            width,
            height,
            Transform::from_scale(scale, scale),
        )
    })
}

/// What `draw` made of the drawing at `path` on a thread of its own. M6.998: elements nested as deep as [`MAX_DEPTH`] need
/// more stack than a window's thread has (running out of it ends the program), and a reader that a damaged file leads to
/// a panic is an error.
fn on_its_own_stack(
    path: &Path,
    draw: impl FnOnce() -> Result<Image8, PhotoError> + Send,
) -> Result<Image8, PhotoError> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("disccraft-svg".to_owned())
            .stack_size(STACK)
            .spawn_scoped(scope, draw)
            .map_err(|error| invalid(path, &error.to_string()))?
            .join()
            .unwrap_or_else(|_| Err(crate::damaged(path)))
    })
}

fn checked_size(path: &Path, width: u32, height: u32) -> Result<(u32, u32), PhotoError> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(invalid(path, "render size out of range"));
    }
    Ok((width, height))
}

/// Parses an SVG file. Relative image links resolve next to the file; text uses the system fonts.
fn load(path: &Path) -> Result<usvg::Tree, PhotoError> {
    let display = path.display().to_string();
    let metadata = std::fs::metadata(path).map_err(|error| PhotoError::Io {
        path: display.clone(),
        message: error.to_string(),
    })?;
    if metadata.len() > MAX_SVG_BYTES {
        return Err(invalid(path, "file too large"));
    }
    let bytes = std::fs::read(path).map_err(|error| PhotoError::Io {
        path: display,
        message: error.to_string(),
    })?;

    let options = usvg::Options {
        resources_dir: path.parent().map(Path::to_path_buf),
        fontdb: system_fonts(),
        ..usvg::Options::default()
    };
    let failed = |error: &dyn std::fmt::Display| invalid(path, &error.to_string());
    let text = std::str::from_utf8(&bytes).map_err(|error| failed(&error))?;
    let document = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..roxmltree::ParsingOptions::default()
        },
    )
    .map_err(|error| failed(&error))?;
    Elements::of(&document)
        .drawn(document.root_element(), 0)
        .map_err(|why| invalid(path, &why))?;
    let tree = usvg::Tree::from_xmltree(&document, &options).map_err(|error| failed(&error))?;
    let size = tree.size();
    if !(size.width() > 0.0 && size.height() > 0.0) {
        return Err(invalid(path, "the drawing has no size"));
    }
    Ok(tree)
}

/// The system fonts, loaded once per process (loading them takes a moment).
fn system_fonts() -> Arc<fontdb::Database> {
    static FONTS: OnceLock<Arc<fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut fonts = fontdb::Database::new();
            fonts.load_system_fonts();
            Arc::new(fonts)
        })
        .clone()
}

fn render(
    path: &Path,
    tree: &usvg::Tree,
    width: u32,
    height: u32,
    transform: Transform,
) -> Result<Image8, PhotoError> {
    Asked {
        left: MAX_SHAPES,
        pixels: width as f32 * height as f32,
        steps: 0.0,
    }
    .group(tree.root(), transform)
    .map_err(|why| invalid(path, &why))?;
    let mut pixmap =
        Pixmap::new(width, height).ok_or_else(|| invalid(path, "render size out of range"))?;
    resvg::render(tree, transform, &mut pixmap.as_mut());
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    Ok(Image8 {
        width,
        height,
        rgba,
    })
}

/// M6.998: how many elements of a drawing's file are drawn, each counted every time another one uses it. Patterns painted
/// with patterns, ten of each ten deep, are a file of 5 KB and ten thousand million shapes: reading it never ended.
struct Elements<'a> {
    named: HashMap<&'a str, roxmltree::Node<'a, 'a>>,
    /// The count of those looked at; `None` while one is (it uses itself: such a use is not drawn).
    known: HashMap<roxmltree::NodeId, Option<u32>>,
}

impl<'a> Elements<'a> {
    fn of(document: &'a roxmltree::Document<'a>) -> Self {
        Self {
            named: document
                .descendants()
                .filter_map(|node| Some((node.attribute("id")?, node)))
                .collect(),
            known: HashMap::new(),
        }
    }

    /// How many are drawn for `node`, itself included; why it is not drawn, when there are more than [`MAX_SHAPES`] or
    /// they are nested deeper than [`MAX_DEPTH`].
    fn drawn(&mut self, node: roxmltree::Node<'a, 'a>, depth: u32) -> Result<u32, String> {
        if let Some(known) = self.known.get(&node.id()) {
            return Ok(known.unwrap_or(0));
        }
        if depth > MAX_DEPTH {
            return Err("the drawing is nested too deeply".to_owned());
        }
        self.known.insert(node.id(), None);
        let mut count = 1_u32;
        let used: Vec<_> = node
            .attributes()
            .flat_map(|attribute| names_in(attribute.name(), attribute.value()))
            .filter_map(|name| self.named.get(name).copied())
            .collect();
        for other in node
            .children()
            .filter(roxmltree::Node::is_element)
            .chain(used)
        {
            count = count.saturating_add(self.drawn(other, depth + 1)?);
        }
        if count > MAX_SHAPES {
            return Err(format!("the drawing has more than {MAX_SHAPES} shapes"));
        }
        self.known.insert(node.id(), Some(count));
        Ok(count)
    }
}

/// The names of the elements the attribute `name` with `value` uses: `href="#a"`, `fill="url(#a)"`.
fn names_in<'a>(name: &str, value: &'a str) -> impl Iterator<Item = &'a str> {
    let whole = (name == "href").then(|| value.trim().strip_prefix('#'));
    value
        .split("url(")
        .skip(1)
        .filter_map(|rest| {
            let inside = rest.split(')').next()?;
            inside.trim_matches([' ', '\'', '"']).strip_prefix('#')
        })
        .chain(whole.flatten())
}

/// M6.998: what a drawing asks of the renderer, looked at before it draws ([`Asked::group`]).
struct Asked {
    /// How many more shapes are looked at.
    left: u32,
    /// The pixels of the picture it is drawn into.
    pixels: f32,
    /// The steps its slow filters take.
    steps: f32,
}

impl Asked {
    /// Looks at what is drawn for `group` with `transform`; why it is not drawn, when it is not: a pattern's tile of more
    /// than [`MAX_TILE`] pixels (a damaged one 4,294,967,295 high asked for 160 GB of memory, which ended the program),
    /// a picture of more than [`MAX_PICTURE`] (one of 30,000 x 30,000 took 6 GB), more than [`MAX_SHAPES`] shapes,
    /// counted each time they are drawn (patterns painted with patterns), or filters that go on for minutes
    /// ([`MAX_FILTER_STEPS`]).
    fn group(&mut self, group: &usvg::Group, transform: Transform) -> Result<(), String> {
        for node in group.children() {
            self.left = self
                .left
                .checked_sub(1)
                .ok_or_else(|| format!("the drawing has more than {MAX_SHAPES} shapes"))?;
            match node {
                usvg::Node::Group(inner) => {
                    self.filters(inner, transform)?;
                    self.group(inner, transform)?;
                }
                usvg::Node::Text(text) => self.group(text.flattened(), transform)?,
                usvg::Node::Path(shape) => {
                    let fill = shape.fill().map(usvg::Fill::paint);
                    let stroke = shape.stroke().map(usvg::Stroke::paint);
                    for paint in [fill, stroke].into_iter().flatten() {
                        self.paint(paint, transform.pre_concat(shape.abs_transform()))?;
                    }
                    continue;
                }
                usvg::Node::Image(picture) => {
                    let (width, height) = (picture.size().width(), picture.size().height());
                    if !matches!(picture.kind(), usvg::ImageKind::SVG(_))
                        && width * height > MAX_PICTURE
                    {
                        return Err(format!(
                            "the drawing has a picture of {width:.0} x {height:.0} pixels, which is too large"
                        ));
                    }
                }
            }
            // What clips, masks and filters a group, and a drawing used as a picture.
            let mut found = Ok(());
            node.subroots(|inner| {
                if found.is_ok() {
                    found = self.group(inner, transform);
                }
            });
            found?;
        }
        Ok(())
    }

    /// Looks at the filters of a group drawn with `transform` whose steps grow with a number in them: a radius, a
    /// matrix's size, a count of octaves.
    fn filters(&mut self, group: &usvg::Group, transform: Transform) -> Result<(), String> {
        use usvg::filter::Kind;
        if group.filters().is_empty() {
            return Ok(());
        }
        let (across, down) = transform.pre_concat(group.abs_transform()).get_scale();
        let area = group.layer_bounding_box();
        let pixels = (area.width() * across * area.height() * down).min(self.pixels);
        for primitive in group
            .filters()
            .iter()
            .flat_map(|filter| filter.primitives())
        {
            let each = match primitive.kind() {
                Kind::Morphology(shape) => {
                    let (x, y) = (shape.radius_x().get(), shape.radius_y().get());
                    (2.0 * x * across + 1.0) * (2.0 * y * down + 1.0)
                }
                Kind::ConvolveMatrix(matrix) => {
                    let size = matrix.matrix();
                    size.columns() as f32 * size.rows() as f32
                }
                // Each octave is some twenty steps.
                Kind::Turbulence(noise) => noise.num_octaves() as f32 * 20.0,
                _ => continue,
            };
            self.steps += pixels * each;
        }
        if self.steps <= MAX_FILTER_STEPS {
            Ok(())
        } else {
            Err("the drawing has filters that take too long".to_owned())
        }
    }

    /// Looks at what a shape drawn with `transform` is painted with.
    fn paint(&mut self, paint: &usvg::Paint, transform: Transform) -> Result<(), String> {
        let usvg::Paint::Pattern(pattern) = paint else {
            return Ok(());
        };
        let whole = transform.pre_concat(pattern.transform());
        let (across, down) = whole.get_scale();
        let rect = pattern.rect();
        let (width, height) = (rect.width() * across, rect.height() * down);
        if width * height <= MAX_TILE {
            self.group(pattern.root(), whole)
        } else {
            Err(format!(
                "the drawing has a pattern of {width:.0} x {height:.0} pixels, which is too large"
            ))
        }
    }
}

fn invalid(path: &Path, message: &str) -> PhotoError {
    crate::of_file(path, message)
}

#[cfg(test)]
mod tests {
    use super::{is_svg, render_svg_fill, render_svg_fit};
    use std::error::Error;
    use std::path::{Path, PathBuf};

    use disccraft_test_support::TempDir;

    /// `body` as the file `name` in a folder of its own (removed with the returned value, M6.629).
    fn write_svg(name: &str, body: &str) -> Result<(TempDir, PathBuf), Box<dyn Error>> {
        let dir = TempDir::new("photo-svg")?;
        let path = dir.join(name);
        std::fs::write(&path, body)?;
        Ok((dir, path))
    }

    fn pixel(image: &crate::Image8, x: u32, y: u32) -> Option<[u8; 4]> {
        let index = usize::try_from((y * image.width + x) * 4).ok()?;
        let bytes = image.rgba.get(index..index + 4)?;
        <[u8; 4]>::try_from(bytes).ok()
    }

    // A 40 x 30 drawing: the left half red, the right half blue.
    const HALVES: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30" viewBox="0 0 40 30">
        <rect x="0" y="0" width="20" height="30" fill="#ff0000"/>
        <rect x="20" y="0" width="20" height="30" fill="#0000ff"/>
    </svg>"##;

    #[test]
    fn a_drawing_fills_the_frame_sharply() -> Result<(), Box<dyn Error>> {
        let (_dir, path) = write_svg("halves.svg", HALVES)?;
        let image = render_svg_fill(&path, 720, 480)?;
        assert_eq!((image.width, image.height), (720, 480));
        assert_eq!(image.rgba.len(), 720 * 480 * 4);
        // Sharp edge: just left of the middle is red, just right is blue.
        assert_eq!(pixel(&image, 358, 240), Some([255, 0, 0, 255]));
        assert_eq!(pixel(&image, 361, 240), Some([0, 0, 255, 255]));
        Ok(())
    }

    #[test]
    fn fit_keeps_the_proportions() -> Result<(), Box<dyn Error>> {
        let (_dir, path) = write_svg("halves-fit.svg", HALVES)?;
        let image = render_svg_fit(&path, 400, 400)?;
        assert_eq!((image.width, image.height), (400, 300));
        Ok(())
    }

    #[test]
    fn broken_files_are_errors() -> Result<(), Box<dyn Error>> {
        let (_dir, path) = write_svg("broken.svg", "<svg")?;
        assert!(render_svg_fill(&path, 100, 100).is_err());
        assert!(render_svg_fill(Path::new("no-such.svg"), 100, 100).is_err());
        let (_ok_dir, ok) = write_svg("ok.svg", HALVES)?;
        assert!(render_svg_fill(&ok, 0, 100).is_err());
        assert!(render_svg_fit(&ok, 100_000, 100).is_err());
        assert!(is_svg(Path::new("logo.SVG")));
        assert!(!is_svg(Path::new("logo.png")));
        Ok(())
    }

    /// M6.998: a drawing that asks the renderer for more than a computer has, or leads it to a panic, is refused with
    /// the file's name. (A pattern 4,294,967,295 high ended the program: 160 GB of memory.)
    #[test]
    fn damaged_drawings_are_refused() -> Result<(), Box<dyn Error>> {
        let drawing = |inside: &str| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="120">{inside}</svg>"#
            )
        };
        let pattern = |height: &str| {
            drawing(&format!(
                r##"<pattern id="p" width="10" height="{height}" patternUnits="userSpaceOnUse">
                    <circle cx="5" cy="5" r="3"/></pattern><rect width="90" height="90" fill="url(#p)"/>"##
            ))
        };
        // Each pattern painted with the one before it, ten times: ten thousand million shapes.
        let mut nested = r#"<pattern id="p0" width="9" height="9" patternUnits="userSpaceOnUse">
            <rect width="3" height="3"/></pattern>"#
            .to_owned();
        for level in 1..11 {
            let below = level - 1;
            let rects =
                format!(r##"<rect width="5" height="5" fill="url(#p{below})"/>"##).repeat(10);
            nested.push_str(&format!(
                r#"<pattern id="p{level}" width="9" height="9" patternUnits="userSpaceOnUse">{rects}</pattern>"#
            ));
        }
        nested.push_str(r##"<rect width="90" height="90" fill="url(#p10)"/>"##);
        let filtered = |filter: &str| {
            drawing(&format!(
                r##"<filter id="f">{filter}</filter><rect width="99" height="99" filter="url(#f)"/>"##
            ))
        };
        for (name, body, says) in [
            (
                "wide",
                filtered(r#"<feMorphology radius="5000"/>"#),
                "filters that take too long",
            ),
            (
                "noise",
                filtered(r#"<feTurbulence baseFrequency="0.5" numOctaves="1000000000"/>"#),
                "filters that take too long",
            ),
            ("tile", pattern("4294967295"), "a pattern of 48 x"),
            ("nested", drawing(&nested), "more than 1000000 shapes"),
            (
                "deep",
                drawing(&format!("{}{}", "<g>".repeat(900), "</g>".repeat(900))),
                "nested too deeply",
            ),
        ] {
            let (_dir, path) = write_svg(&format!("{name}.svg"), &body)?;
            let error = render_svg_fit(&path, 960, 960)
                .err()
                .ok_or("drawn")?
                .to_string();
            assert!(
                error.contains(&format!("{name}.svg: ")) && error.contains(says),
                "{error}"
            );
        }
        // A picture beside the file, by what its header says.
        let (dir, path) = write_svg(
            "picture.svg",
            &drawing(r#"<image href="large.png" width="100" height="100"/>"#),
        )?;
        let side = 30_000_u32.to_be_bytes();
        let png: [&[u8]; 4] = [
            b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR",
            &side,
            &side,
            &[8, 2, 0, 0, 0, 0, 0, 0, 0],
        ];
        std::fs::write(dir.join("large.png"), png.concat())?;
        let error = render_svg_fit(&path, 100, 100).err().ok_or("drawn")?;
        assert!(
            error.to_string().contains("a picture of 30000 x 30000"),
            "{error}"
        );
        // A pattern of an ordinary size is drawn.
        let (_dir, path) = write_svg("pattern.svg", &pattern("10"))?;
        let image = render_svg_fit(&path, 200, 120)?;
        assert_eq!(pixel(&image, 5, 5), Some([0, 0, 0, 255]));
        assert_eq!(pixel(&image, 100, 5), Some([0, 0, 0, 0]));
        // As are patterns painted with patterns as deep as is allowed, on a thread with as much stack as a window's has.
        let mut chain = String::new();
        for level in 0..240 {
            let next = level + 1;
            chain.push_str(&format!(
                r##"<pattern id="p{level}" width="9" height="9" patternUnits="userSpaceOnUse">
                    <rect width="5" height="5" fill="url(#p{next})"/></pattern>"##
            ));
        }
        chain.push_str(r##"<rect width="90" height="90" fill="url(#p0)"/>"##);
        let (_dir, path) = write_svg("chain.svg", &drawing(&chain))?;
        let drawn = std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(move || render_svg_fit(&path, 200, 120).is_ok())?
            .join();
        assert!(drawn.is_ok_and(|drawn| drawn));
        // As are filters of ordinary strength.
        let (_dir, path) = write_svg("filter.svg", &filtered(r#"<feMorphology radius="3"/>"#))?;
        let image = render_svg_fit(&path, 200, 120)?;
        assert_eq!(pixel(&image, 50, 50), Some([0, 0, 0, 255]));
        assert_eq!(pixel(&image, 1, 50), Some([0, 0, 0, 0]));
        Ok(())
    }
}
