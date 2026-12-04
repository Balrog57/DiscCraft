//! M6.624: the pictures of a Blu-ray pop-up menu for the project preview, made on a thread of their own.
//!
//! A tester saw the title stop for a moment when the pop-up opened ("it should be seamless"). The first time a
//! pop-up showed, the preview drew its page on the window's thread: the menu over black and over white (the picture
//! with its transparency), once more for its size and once more for the highlights, a PSD menu's layers read
//! meanwhile. On the tester's project that held the window for 1.8 s while the title went on underneath, so the
//! picture jumped. Encore's preview, as a player, has the pop-up ready before it is asked for.
//!
//! Now a page is drawn here, off the window's thread, twice (over black and over white; the highlight layer comes
//! with the first), with its colour layers; the window only makes the textures. A title with a pop-up starts having
//! every page of it made as soon as it plays, so the pop-up is ready when Pop-up Menu is pressed; a page not yet
//! made is simply not shown until it is, and the title never stops.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use disccraft_project::{Menu, Project};

use crate::menu_editor::MenuTexture;
use crate::project_preview::PopupTexture;

/// The pages kept made (a pop-up seldom has more; the oldest go first past this).
const KEPT_PAGES: usize = 12;

/// A pop-up page drawn, not yet textures.
pub(crate) struct PreparedPopup {
    /// The page's frame (its pixels).
    frame: (u16, u16),
    /// The page with its transparency (straight RGBA).
    picture: egui::ColorImage,
    /// The highlight layer's colours 1 to 3 as white masks.
    highlights: [Option<egui::ColorImage>; 3],
    /// A rich-colour menu's buttons: each one's normal, selected and activated pictures in its own colours.
    colour_states: Vec<Option<[Option<egui::ColorImage>; 3]>>,
}

/// The thread making pop-up pages, and the pages made, by their menu's picture hash.
#[derive(Default)]
pub(crate) struct PopupPages {
    worker: Option<Worker>,
    /// The pages asked for and not yet back.
    asked: HashSet<u64>,
    /// The pages made: the picture, and the highlights for the buttons.
    ready: HashMap<u64, (PopupTexture, MenuTexture)>,
    /// The order the pages came in (the oldest is let go first).
    order: Vec<u64>,
}

struct Worker {
    jobs: Sender<(u64, Box<Project>, Box<Menu>)>,
    results: Receiver<(u64, Result<PreparedPopup, String>)>,
}

impl PopupPages {
    /// The page of `hash` when it is made (the pages back from the thread are taken in first).
    pub(crate) fn get(
        &mut self,
        ctx: &egui::Context,
        hash: u64,
    ) -> Option<(PopupTexture, MenuTexture)> {
        self.take_in(ctx);
        self.ready.get(&hash).cloned()
    }

    /// Whether the page of `hash` is made (the pages back from the thread are taken in first).
    #[cfg(test)]
    pub(crate) fn is_ready(&mut self, ctx: &egui::Context, hash: u64) -> bool {
        self.take_in(ctx);
        self.ready.contains_key(&hash)
    }

    /// Whether the page of `hash` is made or being made.
    pub(crate) fn has(&self, hash: u64) -> bool {
        self.ready.contains_key(&hash) || self.asked.contains(&hash)
    }

    /// Asks for the page of `menu` (its picture hash `hash`) to be made, unless it is made or asked for already.
    pub(crate) fn ask(&mut self, hash: u64, project: &Project, menu: &Menu) {
        if self.has(hash) {
            return;
        }
        if self.worker.is_none() {
            self.worker = start();
        }
        let Some(worker) = &self.worker else {
            return;
        };
        if worker
            .jobs
            .send((hash, Box::new(project.clone()), Box::new(menu.clone())))
            .is_ok()
        {
            let _ = self.asked.insert(hash);
        } else {
            // The thread is gone: a new one next time.
            self.worker = None;
        }
    }

    /// Makes textures of the pages back from the thread (a page that could not be drawn is let go: asked again
    /// the next time it is wanted).
    fn take_in(&mut self, ctx: &egui::Context) {
        let Some(worker) = &self.worker else {
            return;
        };
        loop {
            match worker.results.try_recv() {
                Ok((hash, made)) => {
                    let _ = self.asked.remove(&hash);
                    if let Ok(made) = made {
                        let textures = upload(ctx, hash, made);
                        if self.ready.insert(hash, textures).is_none() {
                            self.order.push(hash);
                        }
                        while self.order.len() > KEPT_PAGES {
                            let oldest = self.order.remove(0);
                            let _ = self.ready.remove(&oldest);
                        }
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.asked.clear();
                    break;
                }
            }
        }
        if !self.asked.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
    }
}

/// Starts the thread (`None` when it cannot be started: no page is made then, and the title plays on).
fn start() -> Option<Worker> {
    let (jobs, queue) = std::sync::mpsc::channel::<(u64, Box<Project>, Box<Menu>)>();
    let (send, results) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("preview-popup".to_owned())
        .spawn(move || {
            for (hash, project, menu) in queue.iter() {
                let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    prepare(&project, &menu)
                }))
                .unwrap_or_else(|_| Err("internal error".to_owned()));
                if send.send((hash, made)).is_err() {
                    break;
                }
            }
        })
        .ok()?;
    Some(Worker { jobs, results })
}

/// Draws a pop-up page: over black and over white (the picture's colours and transparency from the two), the
/// highlight layer with the first, and its colour layers.
pub(crate) fn prepare(project: &Project, menu: &Menu) -> Result<PreparedPopup, String> {
    let over = |shade: u8, (width, height): (usize, usize)| {
        let background = vec![shade; width.saturating_mul(height).saturating_mul(3)];
        disccraft_menu::render_menu_with(
            project,
            menu,
            disccraft_menu::MenuPictures {
                background: Some((&background, width, height)),
                thumbnails: &[],
            },
        )
        .map_err(|error| error.to_string())
    };
    let (width, height) = disccraft_project::frame_size(&project.settings);
    let size = (usize::from(width), usize::from(height));
    let black = over(0, size)?;
    let white = over(255, size)?;
    let frame = (black.width, black.height);
    let (width, height) = (usize::from(frame.0), usize::from(frame.1));
    let rgba = crate::project_preview::matte(&black.rgb, &white.rgb);
    if rgba.len() != width.saturating_mul(height).saturating_mul(4) {
        return Err("the pop-up's picture has another size than its frame".to_owned());
    }
    let picture = egui::ColorImage::from_rgba_unmultiplied([width, height], &rgba);
    let highlights = [1_u8, 2, 3]
        .map(|n| crate::menu_editor::highlight_mask(&black.highlight, width, height, n));
    let colour_states = if menu.rich_highlights {
        menu.buttons
            .iter()
            .map(|button| {
                let states = disccraft_menu::button_color_states(button)?;
                let size = [usize::from(button.rect.w), usize::from(button.rect.h)];
                Some(states.map(|state| {
                    let rgba = state?;
                    (size[0].checked_mul(size[1])?.checked_mul(4)? == rgba.len())
                        .then(|| egui::ColorImage::from_rgba_unmultiplied(size, &rgba))
                }))
            })
            .collect()
    } else {
        Vec::new()
    };
    Ok(PreparedPopup {
        frame,
        picture,
        highlights,
        colour_states,
    })
}

/// The textures of a page made: its picture, and the highlights for the buttons (kept apart from the Menu
/// Viewer's: their hash is the page's turned, so the viewer draws its own).
fn upload(ctx: &egui::Context, hash: u64, made: PreparedPopup) -> (PopupTexture, MenuTexture) {
    let texture = ctx.load_texture(
        format!("preview_popup_{hash:016x}"),
        made.picture,
        egui::TextureOptions::LINEAR,
    );
    let highlights = made.highlights.map(|mask| {
        mask.map(|mask| {
            ctx.load_texture(
                format!("preview_popup_highlight_{hash:016x}"),
                mask,
                egui::TextureOptions::NEAREST,
            )
        })
    });
    let colour_states = made
        .colour_states
        .into_iter()
        .enumerate()
        .map(|(index, states)| {
            states.map(|states| {
                states.map(|state| {
                    state.map(|state| {
                        ctx.load_texture(
                            format!("preview_popup_colour_{hash:016x}_{index}"),
                            state,
                            egui::TextureOptions::NEAREST,
                        )
                    })
                })
            })
        })
        .collect();
    let highlight = MenuTexture {
        hash: !hash,
        handle: texture.clone(),
        highlights,
        colour_states,
        width: made.frame.0,
        height: made.frame.1,
        waiting: false,
    };
    (PopupTexture::new(texture, made.frame), highlight)
}
