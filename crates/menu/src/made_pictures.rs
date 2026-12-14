//! The pictures of the menus as they are drawn: a background the size of the frame, an image layer or a part of a PSD the
//! size of its box, kept while the program runs (M6.1012). A menu is drawn again at every change in the editor, and a
//! moving one for each of its frames: its photos were read from their files, decoded and made smaller each time.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use crate::MenuError;
use crate::draw::SourceImage;

/// The most bytes of pictures kept; past that, those drawn longest ago go.
const KEPT: usize = 128 << 20;

/// What a picture is of its file, and how it was made from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Made {
    /// The menu's background, over the whole frame; `opaque` without the file's alpha channel.
    Background { opaque: bool },
    /// An image layer, no larger than its box.
    Layer { opaque: bool },
    /// A picture as its file has it (a slide in a button); `opaque` without the file's alpha channel.
    Whole { opaque: bool },
    /// A part of a layered document (`over_video`: of one whose bottom layer gives way to a video).
    Part { over_video: bool, part: Part },
}

/// A part of a layered document ([`disccraft_photo::PsdPages`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    /// The layers under the button sets.
    Shared,
    /// Those over them.
    Over,
    /// A page whole, by its number.
    Page(usize),
    /// A button set of a page, and its video frame, by their numbers.
    Set(usize, usize),
    Frame(usize, usize),
}

/// A picture's file as it was when it was made, what it is of it, and the size asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    file: PathBuf,
    length: u64,
    changed: SystemTime,
    made: Made,
    size: (usize, usize),
}

/// The pictures kept, the one drawn longest ago first.
static PICTURES: Mutex<Vec<(Key, Arc<SourceImage>)>> = Mutex::new(Vec::new());

/// The picture `made` of `file` for a place of `size`: the one kept while the file stays as it is, else what `make`
/// gives. (Frames drawn side by side may each make it the first time: none waits for another.)
pub(crate) fn picture(
    file: &Path,
    made: Made,
    size: (usize, usize),
    make: impl FnOnce() -> Result<SourceImage, MenuError>,
) -> Result<Arc<SourceImage>, MenuError> {
    let key = std::fs::metadata(file).ok().and_then(|metadata| {
        Some(Key {
            file: file.to_path_buf(),
            length: metadata.len(),
            changed: metadata.modified().ok()?,
            made,
            size,
        })
    });
    let Some(key) = key else {
        return make().map(Arc::new);
    };
    if let Ok(mut pictures) = PICTURES.lock()
        && let Some(at) = pictures.iter().position(|(known, _)| *known == key)
    {
        let known = pictures.remove(at);
        let picture = Arc::clone(&known.1);
        pictures.push(known);
        return Ok(picture);
    }
    let picture = Arc::new(make()?);
    if picture.data.len() <= KEPT / 2
        && let Ok(mut pictures) = PICTURES.lock()
    {
        // One made of the file as it was before, or by another thread meanwhile, goes.
        pictures.retain(|(known, _)| {
            known.file != key.file || known.made != key.made || known.size != key.size
        });
        pictures.push((key, Arc::clone(&picture)));
        let mut bytes: usize = pictures.iter().map(|(_, known)| known.data.len()).sum();
        while bytes > KEPT && pictures.len() > 1 {
            bytes = bytes.saturating_sub(pictures.remove(0).1.data.len());
        }
    }
    Ok(picture)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::Cell;
    use std::path::Path;

    use disccraft_project::{GraphicKind, MenuBackground, MenuGraphic, Orientation, Project, Rect};

    thread_local! {
        /// How many pictures this thread has read from their files.
        static READ: Cell<usize> = const { Cell::new(0) };
    }

    pub(crate) fn count_a_file_read() {
        READ.set(READ.get() + 1);
    }

    /// A picture of `size` whose pixels all differ from their neighbours, `shade` in its blue, half of it clear.
    fn photo(path: &Path, size: (u32, u32), shade: u8) {
        let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        let mut encoder = png::Encoder::new(file, size.0, size.1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let pixels: Vec<u8> = (0..size.1)
            .flat_map(|y| {
                (0..size.0).flat_map(move |x| {
                    let clear = if x * 2 < size.0 { 255 } else { (x + y) as u8 };
                    [(x * 7) as u8, (y * 5) as u8, shade, clear]
                })
            })
            .collect();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
    }

    /// M6.1012: a menu drawn again takes the photos behind and on it as they were made the first time (each was read from its
    /// file, decoded and made smaller every time, for every frame of a moving menu), until their files change.
    #[test]
    fn a_menus_photos_are_read_once() {
        let dir = disccraft_test_support::TempDir::new("menu-photos").unwrap();
        let (behind, layer) = (dir.path().join("behind.png"), dir.path().join("layer.png"));
        photo(&behind, (1200, 900), 40);
        photo(&layer, (300, 200), 90);
        let mut project = Project::default();
        let background = project.add_asset(&behind).unwrap();
        let image = project.add_asset(&layer).unwrap();
        // The same picture larger and smaller than its file, and on its side.
        let graphic = |rect: Rect, orientation: Orientation| MenuGraphic {
            rect,
            kind: GraphicKind::Image { asset: image },
            opacity: 80,
            shadow: None,
            orientation,
            hidden: false,
            locked: false,
            replacement: false,
            effects: disccraft_project::LayerEffects::default(),
        };
        let place = |x, y, w, h| Rect { x, y, w, h };
        let id = project.add_menu(None).unwrap();
        let menu = project.menus.get_mut(&id).unwrap();
        menu.background = MenuBackground::Image { asset: background };
        menu.graphics = vec![
            graphic(place(30, 40, 400, 300), Orientation::default()),
            graphic(place(300, 200, 90, 60), Orientation::default()),
            graphic(place(500, 100, 60, 90), Orientation::default().rotated(1)),
        ];
        let draw = |project: &Project| {
            READ.set(0);
            let menu = project.menus.get(&id).unwrap();
            let drawn = crate::render_menu_preview(project, menu).unwrap();
            (drawn.rgb, READ.get())
        };
        // (The layer in two sizes: on its side it is as large as upright.)
        let (first, read) = draw(&project);
        assert_eq!(read, 3);
        let (again, read) = draw(&project);
        assert!(again == first);
        assert_eq!(read, 0);

        // Another picture in the file: it is read again, and shown.
        photo(&layer, (310, 200), 200);
        let (changed, read) = draw(&project);
        assert!(changed != first);
        assert_eq!(read, 2);
        // So it is without its alpha channel.
        if let Some(asset) = project.assets.get_mut(&image) {
            asset.ignore_alpha = true;
        }
        let (opaque, read) = draw(&project);
        assert!(opaque != changed);
        assert_eq!(read, 2);
    }
}
