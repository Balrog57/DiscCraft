//! Graphic layers (images and shapes) on the menu viewer: selecting, moving and resizing them, their property
//! sheet, and placing them from the Library panel.

use crate::app::{DiscCraftApp, Selection};
use crate::i18n::{tl, tlf};
use crate::menu_editor::{DragKind, HANDLE, clamp_rect, to_canvas, to_frame_point};
use crate::widgets::CraftTips as _;
use crate::widgets::CraftWidgets as _;
use disccraft_project::{
    AssetId, AssetKind, GraphicKind, Link, Menu, MenuGraphic, MenuId, Rect, ShapeKind, TimelineId,
};
use egui::Ui;
use serde_json::json;

/// A graphic being moved or resized on the menu viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GraphicDrag {
    pub(crate) menu: MenuId,
    pub(crate) index: usize,
    pub(crate) kind: DragKind,
    /// The rectangle when the drag started (frame pixels).
    pub(crate) start: Rect,
    /// Where the pointer was when the drag started (canvas).
    pub(crate) origin: egui::Pos2,
    /// The rectangle now (frame pixels).
    pub(crate) now: Rect,
}

/// The rectangle a drag has reached: moved by the pointer's travel, or resized from its bottom-right corner.
pub(crate) fn dragged_graphic_rect(
    drag: &GraphicDrag,
    point: egui::Pos2,
    frame: (u16, u16),
    canvas: egui::Rect,
) -> Rect {
    let (x0, y0) = to_frame_point(drag.origin, frame, canvas);
    let (x1, y1) = to_frame_point(point, frame, canvas);
    let dx = x1.saturating_sub(x0);
    let dy = y1.saturating_sub(y0);
    let rect = match drag.kind {
        DragKind::Move => Rect {
            x: u16::try_from(i32::from(drag.start.x).saturating_add(dx).max(0)).unwrap_or(u16::MAX),
            y: u16::try_from(i32::from(drag.start.y).saturating_add(dy).max(0)).unwrap_or(u16::MAX),
            w: drag.start.w,
            h: drag.start.h,
        },
        DragKind::Resize => Rect {
            x: drag.start.x,
            y: drag.start.y,
            w: u16::try_from(i32::from(drag.start.w).saturating_add(dx).max(1)).unwrap_or(u16::MAX),
            h: u16::try_from(i32::from(drag.start.h).saturating_add(dy).max(1)).unwrap_or(u16::MAX),
        },
    };
    clamp_rect(rect, frame)
}

/// The names of the layer effects a graphic has, or "None".
pub(crate) fn effects_summary(effects: &disccraft_project::LayerEffects) -> String {
    let names: Vec<&str> = [
        (effects.stroke.is_some(), tl!("Stroke")),
        (effects.outer_glow.is_some(), tl!("Outer Glow")),
        (effects.inner_glow.is_some(), tl!("Inner Glow")),
        (effects.bevel.is_some(), tl!("Bevel")),
        (effects.overlay.is_some(), tl!("Color Overlay")),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    if names.is_empty() {
        tl!("None").to_owned()
    } else {
        names.join(", ")
    }
}

/// Encore's names for the shapes.
pub(crate) fn shape_label(shape: ShapeKind) -> &'static str {
    match shape {
        ShapeKind::Rectangle => tl!("Rectangle"),
        ShapeKind::RoundedRectangle => tl!("Rounded Rectangle"),
        ShapeKind::Ellipse => tl!("Ellipse"),
    }
}

impl DiscCraftApp {
    /// The graphic selected on `menu`, when there is one.
    pub(crate) fn selected_menu_graphic(&self, menu: MenuId) -> Option<usize> {
        if self.selection != Selection::Menu(menu) {
            return None;
        }
        let index = self.selected_graphic?;
        self.session
            .project
            .menu(menu)?
            .graphics
            .get(index)
            .map(|_| index)
    }

    /// Selects graphic `index` of `menu` (buttons and texts are deselected) and shows its sheet.
    pub(crate) fn select_menu_graphic(&mut self, menu: MenuId, index: usize) {
        self.select(Selection::Menu(menu));
        self.selected_graphic = Some(index);
    }

    /// Edit ▸ Clear with a graphic selected: removes it. Returns whether one was removed.
    pub(crate) fn remove_selected_graphic(&mut self) -> bool {
        let Selection::Menu(menu) = self.selection else {
            return false;
        };
        let Some(index) = self.selected_menu_graphic(menu) else {
            return false;
        };
        self.selected_graphic = None;
        let _ = self.run_command(
            "menu.removeGraphic",
            json!({ "menu": menu.0, "index": index }),
        );
        true
    }

    /// The frame rectangle of each graphic (the dragged one where it is being dragged to).
    fn graphic_rects(&self, menu: &Menu) -> Vec<Rect> {
        menu.graphics
            .iter()
            .enumerate()
            .map(|(index, graphic)| {
                let rect = self
                    .graphic_drag
                    .filter(|drag| drag.menu == menu.id && drag.index == index)
                    .map_or(graphic.rect, |drag| drag.now);
                // As drawn: turned by its free angle.
                disccraft_project::rotated_bounds(rect, graphic.orientation.angle)
            })
            .collect()
    }

    /// Outlines the selected graphic with a resize handle at its bottom-right corner.
    pub(crate) fn draw_menu_graphics(
        &self,
        ui: &Ui,
        menu: &Menu,
        frame: (u16, u16),
        canvas: egui::Rect,
    ) {
        let Some(selected) = self.selected_menu_graphic(menu.id) else {
            return;
        };
        let Some(rect) = self.graphic_rects(menu).get(selected).copied() else {
            return;
        };
        let outline = to_canvas(rect, frame, canvas);
        let color = crate::theme::GUIDE_ACCENT.get();
        let painter = ui.painter();
        painter.rect_stroke(
            outline,
            0.0,
            egui::Stroke::new(crate::theme::HAIRLINE, color),
            egui::StrokeKind::Outside,
        );
        let handle = egui::Rect::from_min_size(
            outline.max - egui::vec2(HANDLE, HANDLE),
            egui::vec2(HANDLE, HANDLE),
        );
        painter.rect_filled(handle, 0.0, color);
    }

    /// The graphic under `point` (topmost first) and whether its resize handle was hit.
    pub(crate) fn hit_graphic(
        &self,
        menu: &Menu,
        frame: (u16, u16),
        canvas: egui::Rect,
        point: egui::Pos2,
    ) -> Option<(usize, DragKind)> {
        let selected = self.selected_menu_graphic(menu.id);
        // A hidden or locked graphic (the Layers panel) is not picked.
        self.graphic_rects(menu)
            .iter()
            .enumerate()
            .rev()
            .filter(|(index, _)| {
                menu.graphics
                    .get(*index)
                    .is_some_and(|graphic| !graphic.hidden && !graphic.locked)
            })
            .find_map(|(index, rect)| {
                let on_canvas = to_canvas(*rect, frame, canvas);
                if !on_canvas.contains(point) {
                    return None;
                }
                let handle = egui::Rect::from_min_size(
                    on_canvas.max - egui::vec2(HANDLE, HANDLE),
                    egui::vec2(HANDLE, HANDLE),
                );
                let kind = if selected == Some(index) && handle.contains(point) {
                    DragKind::Resize
                } else {
                    DragKind::Move
                };
                Some((index, kind))
            })
    }

    /// Presses on a graphic with the selection tool: selects it and starts a move or resize (unless it was a
    /// click).
    pub(crate) fn press_graphic(
        &mut self,
        menu: &Menu,
        index: usize,
        kind: DragKind,
        point: egui::Pos2,
        released: bool,
    ) {
        self.select_menu_graphic(menu.id, index);
        if released {
            return;
        }
        if let Some(graphic) = menu.graphics.get(index) {
            self.graphic_drag = Some(GraphicDrag {
                menu: menu.id,
                index,
                kind,
                start: graphic.rect,
                origin: point,
                now: graphic.rect,
            });
        }
    }

    /// Follows a graphic drag; on release sets the rectangle (one undo step).
    pub(crate) fn continue_graphic_drag(
        &mut self,
        ui: &Ui,
        menu: &Menu,
        frame: (u16, u16),
        canvas: egui::Rect,
    ) {
        let Some(mut drag) = self.graphic_drag else {
            return;
        };
        if drag.menu != menu.id {
            self.graphic_drag = None;
            return;
        }
        if let Some(point) = ui.input(|i| i.pointer.interact_pos()) {
            drag.now = dragged_graphic_rect(&drag, point, frame, canvas);
        }
        if !ui.input(|i| i.pointer.any_released()) {
            self.graphic_drag = Some(drag);
            return;
        }
        self.graphic_drag = None;
        if drag.now != drag.start {
            self.set_graphic_field(
                menu.id,
                drag.index,
                json!({ "x": drag.now.x, "y": drag.now.y, "w": drag.now.w, "h": drag.now.h }),
            );
        }
    }

    /// Runs `menu.setGraphic` with `fields` for graphic `index`.
    fn set_graphic_field(&mut self, menu: MenuId, index: usize, fields: serde_json::Value) {
        let mut params = json!({ "menu": menu.0, "index": index });
        if let (Some(map), Some(extra)) = (params.as_object_mut(), fields.as_object()) {
            for (key, value) in extra {
                let _ = map.insert(key.clone(), value.clone());
            }
        }
        let _ = self.run_command("menu.setGraphic", params);
    }

    /// Edit ▸ Copy (and Cut) with a graphic layer chosen in the menu: keeps it for Edit ▸ Paste as Subpicture.
    /// Returns whether one was chosen.
    pub(crate) fn copy_selected_graphic(&mut self) -> bool {
        let Some(menu) = self.edit_menu_target() else {
            return false;
        };
        let Some(graphic) = self.selected_menu_graphic(menu).and_then(|index| {
            self.session
                .project
                .menu(menu)
                .and_then(|found| found.graphics.get(index))
                .cloned()
        }) else {
            return false;
        };
        self.graphic_clipboard = Some(graphic);
        self.status =
            tl!("Copied the layer: select a button and choose Paste as Subpicture").to_string();
        true
    }

    /// Edit ▸ Paste as Subpicture (Shift+Ctrl+V, Encore): the copied layer's shape, where it covers the one button
    /// chosen, becomes colour 1 of that button's subpicture.
    pub(crate) fn paste_as_subpicture(&mut self) {
        let Some(menu) = self.edit_menu_target() else {
            return;
        };
        let (Some(graphic), [button]) = (
            self.graphic_clipboard.clone(),
            self.selected_buttons.as_slice(),
        ) else {
            self.status = tl!("Copy a layer and select one button first").to_string();
            return;
        };
        let button = *button;
        let Ok(graphic) = serde_json::to_value(&graphic) else {
            return;
        };
        if self
            .run_command(
                "button.pasteSubpicture",
                json!({ "menu": menu.0, "button": button, "graphic": graphic }),
            )
            .is_some()
        {
            self.status = tl!("Pasted as the button's subpicture").to_string();
        }
    }

    /// Object ▸ Convert to Replacement Layer (`true`) / Convert to Object (`false`) for the selected graphic, when
    /// it is not that already. Returns whether a graphic was changed.
    pub(crate) fn set_selected_replacement(&mut self, replacement: bool) -> bool {
        let Some(menu) = self.edit_menu_target() else {
            return false;
        };
        let Some(index) = self.selected_menu_graphic(menu) else {
            return false;
        };
        let current = self
            .session
            .project
            .menu(menu)
            .and_then(|found| found.graphics.get(index))
            .map(|graphic| graphic.replacement);
        if current != Some(!replacement) {
            return false;
        }
        self.set_graphic_field(menu, index, json!({ "replacement": replacement }));
        true
    }

    /// A still dropped on a replacement layer (Encore): it takes the layer's place, scaled to fit the layer with its
    /// own shape and centred there; the layer's opacity, shadow and turn stay.
    pub(crate) fn replace_layer_image(&mut self, menu: MenuId, index: usize, asset: AssetId) {
        self.after_reading(self.still_file(asset), move |app| {
            app.replace_layer_image_read(menu, index, asset);
        });
    }

    /// The file of the still `asset`, for [`Self::after_reading`].
    fn still_file(&self, asset: AssetId) -> Vec<std::path::PathBuf> {
        let found = self.session.project.assets.get(&asset);
        found
            .map(|found| found.media_file().into_owned())
            .into_iter()
            .collect()
    }

    /// [`Self::replace_layer_image`] once the still is read.
    fn replace_layer_image_read(&mut self, menu: MenuId, index: usize, asset: AssetId) {
        let Some(rect) = self
            .session
            .project
            .menu(menu)
            .and_then(|found| found.graphics.get(index))
            .map(|graphic| graphic.rect)
        else {
            return;
        };
        let fitted = replacement_rect(rect, self.size_on_menu(menu, asset));
        self.set_graphic_field(
            menu,
            index,
            json!({ "asset": asset.0, "x": fitted.x, "y": fitted.y, "w": fitted.w, "h": fitted.h }),
        );
        self.select_menu_graphic(menu, index);
    }

    /// Places a shape from the Library in the middle of the open menu and selects it.
    pub(crate) fn place_shape(&mut self, menu: MenuId, shape: ShapeKind) {
        self.place_shape_at(menu, shape, None);
    }

    /// Places a shape from the Library with its top left corner at `top_left` (the middle when `None`) and
    /// selects it.
    pub(crate) fn place_shape_at(
        &mut self,
        menu: MenuId,
        shape: ShapeKind,
        top_left: Option<(u16, u16)>,
    ) {
        let mut params = json!({ "menu": menu.0, "shape": shape.as_str(), "color": "#FFFFFF" });
        if let (Some((x, y)), Some(map)) = (top_left, params.as_object_mut()) {
            // A new shape is a third of the frame: it starts at the point, moved in so it stays in the frame.
            let (width, height) = disccraft_project::frame_size(&self.session.project.settings);
            let (w, h) = (width / 3, height / 3);
            map.insert("x".to_owned(), json!(x.min(width.saturating_sub(w))));
            map.insert("y".to_owned(), json!(y.min(height.saturating_sub(h))));
        }
        let placed = self.run_command("menu.addShape", params);
        self.select_placed_graphic(menu, placed);
    }

    /// Places an image asset on the open menu at its own size (shrunk to fit half the frame), centred.
    pub(crate) fn place_image(&mut self, menu: MenuId, asset: AssetId) {
        self.place_image_at(menu, asset, None);
    }

    /// A Project panel row dropped on the menu canvas (Encore: dragging assets and timelines into a menu): an
    /// image becomes a graphic at the drop point; a timeline, slideshow, playlist or chapter playlist becomes a
    /// button there, named after it and linked to it.
    /// A pick whip dropped on the menu (Encore): on a button it links to the menu at that button, elsewhere to the
    /// menu. The button under it is outlined while it hovers.
    fn menu_pick_whip(
        &mut self,
        ui: &Ui,
        menu: &Menu,
        frame: (u16, u16),
        response: &egui::Response,
    ) {
        use crate::pickwhip::{PickWhip, exact_link_for_drop, released};
        let Some(point) = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|point| response.rect.contains(*point))
        else {
            return;
        };
        let button = self
            .hit_button(menu, frame, response.rect, point)
            .map(|(index, _)| index);
        let root = self.session.project.menu_root(menu.id);
        let link = disccraft_project::Link::Menu {
            id: menu.id,
            button: button.and_then(|index| u32::try_from(index).ok()),
        };
        let node = crate::flowchart::NodeId::Menu(root);
        // Outlined when a drop links here; the tether says whether it does (M6.518). An asset field's pick whip is
        // refused (M6.520).
        crate::pickwhip::refuse_asset_whip(response);
        if let Some(payload) = response.dnd_hover_payload::<PickWhip>() {
            let links = exact_link_for_drop(payload.0, node, link.clone()).is_some();
            crate::pickwhip::aim(ui.ctx(), links);
            if links {
                let area = button
                    .and_then(|index| menu.buttons.get(index))
                    .map_or(response.rect, |found| {
                        to_canvas(found.rect, frame, response.rect)
                    });
                crate::pickwhip::mark_target(ui.painter(), area);
            }
        }
        if let Some(payload) = released::<PickWhip>(response)
            && let Some((command, base, link)) = exact_link_for_drop(payload.0, node, link)
        {
            self.apply_link(command, base, &link);
        }
        // M6.579: a chapter marker dragged from the Timeline panel onto a button links the button to that chapter
        // (Encore); the button is outlined while it hovers.
        use crate::timeline_view::ChapterLink;
        if let Some(index) = button {
            if response.dnd_hover_payload::<ChapterLink>().is_some()
                && let Some(found) = menu.buttons.get(index)
            {
                crate::pickwhip::mark_target(
                    ui.painter(),
                    to_canvas(found.rect, frame, response.rect),
                );
            }
            if let Some(payload) = released::<ChapterLink>(response) {
                let link = disccraft_project::Link::Timeline {
                    id: payload.timeline,
                    chapter: payload.chapter,
                };
                if self.run_link_command_pub(
                    "button.setLink",
                    json!({ "menu": menu.id.0, "button": index }),
                    &link,
                ) {
                    self.select_only_button(menu.id, index);
                }
            }
        } else if released::<ChapterLink>(response).is_some() {
            self.status = tl!("Drop the chapter marker on a button to link it").to_string();
        }
    }

    pub(crate) fn accept_canvas_drop(
        &mut self,
        ui: &Ui,
        menu: &Menu,
        frame: (u16, u16),
        response: &egui::Response,
    ) {
        use crate::project_panel::DragRow;
        self.menu_pick_whip(ui, menu, frame, response);
        if response.dnd_hover_payload::<DragRow>().is_some()
            || response
                .dnd_hover_payload::<crate::library_panel::LibraryDrag>()
                .is_some()
        {
            let _ = ui.painter().rect_stroke(
                response.rect,
                0.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
        }
        let drop_point = |ui: &Ui| {
            let point = ui
                .input(|i| i.pointer.interact_pos())
                .unwrap_or(response.rect.center());
            let (x, y) = to_frame_point(point, frame, response.rect);
            (
                u16::try_from(x.clamp(0, i32::from(frame.0.saturating_sub(1)))).unwrap_or(0),
                u16::try_from(y.clamp(0, i32::from(frame.1.saturating_sub(1)))).unwrap_or(0),
            )
        };
        // A Library item: placed at the drop point (Encore).
        if let Some(payload) =
            crate::pickwhip::released::<crate::library_panel::LibraryDrag>(response)
        {
            let at = drop_point(ui);
            self.drop_library_item(menu.id, payload.0, at);
            return;
        }
        let Some(payload) = crate::pickwhip::released::<DragRow>(response) else {
            return;
        };
        let (x, y) = drop_point(ui);
        let id = payload.0;
        let project = &self.session.project;

        if let Some(asset) = project.assets.get(&AssetId(id)) {
            if asset.kind == AssetKind::Image {
                // On a replacement layer the still takes the layer's place (Encore); elsewhere it is a new layer.
                match replacement_layer_at(menu, (x, y)) {
                    Some(index) => self.replace_layer_image(menu.id, index, AssetId(id)),
                    None => self.place_image_at(menu.id, AssetId(id), Some((x, y))),
                }
            } else {
                self.status =
                    tl!("Drop an image, a timeline, a slideshow or a playlist on the menu")
                        .to_string();
            }
            return;
        }
        let dropped = if let Some(timeline) = project.timelines.get(&TimelineId(id)) {
            Some((
                timeline.name.clone(),
                Link::Timeline {
                    id: TimelineId(id),
                    chapter: 0,
                },
            ))
        } else if let Some(slideshow) = project.slideshows.get(&id) {
            Some((slideshow.name.clone(), Link::Slideshow { id }))
        } else if let Some(playlist) = project.playlists.get(&id) {
            Some((playlist.name.clone(), Link::Playlist { id }))
        } else {
            project
                .chapter_playlists
                .get(&id)
                .map(|list| (list.name.clone(), Link::ChapterPlaylist { id }))
        };
        let Some((label, link)) = dropped else {
            self.status =
                tl!("Drop an image, a timeline, a slideshow or a playlist on the menu").to_string();
            return;
        };
        // A default-sized button centred on the drop point (kept inside the frame).
        let size = disccraft_project::auto_button_rect(0, &project.settings);
        let rect = clamp_rect(
            Rect {
                x: x.saturating_sub(size.w / 2),
                y: y.saturating_sub(size.h / 2),
                w: size.w,
                h: size.h,
            },
            frame,
        );
        let mut params = json!({ "menu": menu.id.0, "label": label, "rect": { "x": rect.x, "y": rect.y, "w": rect.w, "h": rect.h } });
        if let (Some(map), Ok(target)) = (params.as_object_mut(), serde_json::to_value(&link)) {
            let _ = map.insert("target".to_owned(), target);
        }
        let added = self.run_command("menu.addButton", params);
        if let Some(index) = added
            .as_ref()
            .and_then(|value| value.get("button"))
            .and_then(serde_json::Value::as_u64)
            .and_then(|index| usize::try_from(index).ok())
        {
            self.select_only_button(menu.id, index);
        }
    }

    /// The size of the still `asset` in pixels of `menu`'s frame, at its own lines and as wide as it is seen: M6.1049: a
    /// DVD menu's pixels are not square (a fifth wider than high on an NTSC 16:9 one, two fifths on a PAL one, a ninth
    /// narrower on an NTSC 4:3 one), and a photo put on it pixel by pixel was shown out of shape by as much. `None` when it
    /// cannot be read. (A still has no media probe: its size is the picture's.)
    pub(crate) fn size_on_menu(&mut self, menu: MenuId, asset: AssetId) -> Option<(f64, f64)> {
        let frame = disccraft_project::frame_size(&self.session.project.settings);
        let shown = self
            .session
            .project
            .menu(menu)
            .map(|menu| f64::from(crate::menu_editor::menu_aspect(menu, frame)))?;
        let path = self.still_file(asset).into_iter().next()?;
        let (width, height) = if disccraft_photo::is_svg(&path) {
            // A drawing has no pixels of its own: as large as the frame.
            let (wide, high) = (u32::from(frame.0), u32::from(frame.1));
            let drawn = disccraft_photo::render_svg_fit(&path, wide, high).ok()?;
            (drawn.width, drawn.height)
        } else {
            disccraft_photo::picture_size(&path).ok()?
        };
        let pixel = f64::from(self.slide_pixel(asset).unwrap_or(1.0));
        let frame_pixel = shown * f64::from(frame.1) / f64::from(frame.0.max(1));
        (width > 0 && height > 0 && frame_pixel > 0.0)
            .then(|| (f64::from(width) * pixel / frame_pixel, f64::from(height)))
    }

    /// Places an image asset on the menu: at `top_left`, or centred when `None`; at its own size, shrunk to fit
    /// half the frame, in the shape it is seen in ([`Self::size_on_menu`]), once it is read.
    pub(crate) fn place_image_at(
        &mut self,
        menu: MenuId,
        asset: AssetId,
        top_left: Option<(u16, u16)>,
    ) {
        self.after_reading(self.still_file(asset), move |app| {
            app.place_read_image_at(menu, asset, top_left);
        });
    }

    /// [`Self::place_image_at`] once the picture is read.
    fn place_read_image_at(&mut self, menu: MenuId, asset: AssetId, top_left: Option<(u16, u16)>) {
        let (frame_w, frame_h) = disccraft_project::frame_size(&self.session.project.settings);
        let size = self.size_on_menu(menu, asset);
        let (w, h) = within_half((frame_w, frame_h), size);
        let (x, y) = match top_left {
            Some((x, y)) => (
                x.min(frame_w.saturating_sub(w)),
                y.min(frame_h.saturating_sub(h)),
            ),
            None => (frame_w.saturating_sub(w) / 2, frame_h.saturating_sub(h) / 2),
        };
        let placed = self.run_command(
            "menu.addImage",
            json!({ "menu": menu.0, "asset": asset.0, "x": x, "y": y, "w": w, "h": h }),
        );
        self.select_placed_graphic(menu, placed);
    }

    fn select_placed_graphic(&mut self, menu: MenuId, placed: Option<serde_json::Value>) {
        if let Some(index) = placed
            .as_ref()
            .and_then(|value| value.get("index"))
            .and_then(serde_json::Value::as_u64)
            .and_then(|index| usize::try_from(index).ok())
        {
            self.select_menu_graphic(menu, index);
            self.show_panel(crate::workspace::Panel::MenuViewer);
        }
    }

    /// The graphic's property sheet: what it is, its colour and opacity, its position and size, its place in the
    /// stacking order.
    pub(crate) fn graphic_sheet(&mut self, ui: &mut Ui, menu: MenuId, index: usize) {
        let Some(graphic) = self
            .session
            .project
            .menu(menu)
            .and_then(|m| m.graphics.get(index))
            .cloned()
        else {
            return;
        };
        let count = self
            .session
            .project
            .menu(menu)
            .map_or(0, |m| m.graphics.len());
        let project = self.session.project.clone();
        match graphic.kind {
            GraphicKind::Image { .. } => crate::properties::sheet_title(ui, tl!("Image")),
            GraphicKind::Shape { .. } => crate::properties::sheet_title(ui, tl!("Shape")),
        }

        match graphic.kind {
            GraphicKind::Image { asset } => {
                let name = project
                    .assets
                    .get(&asset)
                    .map_or_else(|| tl!("(missing)").to_string(), |asset| asset.name.clone());
                crate::properties::text_row(ui, tl!("Image:"), &name);
            }
            GraphicKind::Shape { shape, color } => {
                let mut chosen = None;
                ui.horizontal(|ui| {
                    crate::properties::prop_label(ui, tl!("Shape:"));
                    chosen = crate::select::Choice::new(tl!("Shape:"), shape)
                        .options(ShapeKind::ALL.map(|kind| (kind, shape_label(kind))))
                        .show(ui)
                        .picked;
                });
                if let Some(kind) = chosen
                    && kind != shape
                {
                    self.set_graphic_field(menu, index, json!({ "shape": kind.as_str() }));
                }
                let mut rgb = crate::app::rgb_to_f32(color);
                let mut changed = false;
                ui.horizontal(|ui| {
                    crate::properties::prop_label(ui, tl!("Color:"));
                    changed = ui.color_well(tl!("Color:"), &mut rgb).changed();
                });
                if changed {
                    let [r, g, b] = crate::app::rgb_from_f32(rgb);
                    self.set_graphic_field(
                        menu,
                        index,
                        json!({ "color": format!("#{r:02X}{g:02X}{b:02X}") }),
                    );
                }
            }
        }

        let mut opacity = graphic.opacity;
        let mut opacity_changed = false;
        ui.horizontal(|ui| {
            crate::properties::prop_label(ui, tl!("Opacity:"));
            opacity_changed = ui
                .add(
                    crate::widgets::Number::new(&mut opacity)
                        .label(tl!("Opacity:"))
                        .range(1..=100)
                        .suffix("%"),
                )
                .drag_stopped();
        });
        if opacity_changed && opacity != graphic.opacity {
            self.set_graphic_field(menu, index, json!({ "opacity": opacity }));
        }
        // M6.332: its layer effects (a stroke, glows, a bevel, a colour over it).
        ui.horizontal(|ui| {
            crate::properties::prop_label(ui, tl!("Effects:"));
            let named = effects_summary(&graphic.effects);
            if ui
                .push_button(tl!("Layer Effects…"))
                .tip(named.clone())
                .clicked()
            {
                self.open_effects_dialog(menu, index);
            }
            ui.label(egui::RichText::new(named).weak());
        });
        ui.divider();

        let (frame_w, frame_h) = disccraft_project::frame_size(&project.settings);
        let mut rect = graphic.rect;
        let mut rect_changed = false;
        for (label, value, max) in [
            (tl!("X:"), &mut rect.x, frame_w.saturating_sub(1)),
            (tl!("Y:"), &mut rect.y, frame_h.saturating_sub(1)),
            (tl!("Width:"), &mut rect.w, frame_w),
            (tl!("Height:"), &mut rect.h, frame_h),
        ] {
            ui.horizontal(|ui| {
                crate::properties::prop_label(ui, label);
                let response = ui.add(crate::widgets::Number::new(value).range(1.min(max)..=max));
                if response.drag_stopped() || (response.changed() && !response.dragged()) {
                    rect_changed = true;
                }
            });
        }
        if rect_changed && rect != graphic.rect {
            let rect = clamp_rect(rect, (frame_w, frame_h));
            self.set_graphic_field(
                menu,
                index,
                json!({ "x": rect.x, "y": rect.y, "w": rect.w, "h": rect.h }),
            );
        }
        ui.divider();

        ui.horizontal(|ui| {
            crate::properties::prop_label(ui, tl!("Order:"));
            if ui
                .add_enabled(
                    index.saturating_add(1) < count,
                    crate::widgets::button(tl!("Bring Forward")),
                )
                .clicked()
            {
                let _ = self.run_command(
                    "menu.moveGraphic",
                    json!({ "menu": menu.0, "from": index, "to": index.saturating_add(1) }),
                );
                self.selected_graphic = Some(index.saturating_add(1));
            }
            if ui
                .add_enabled(index > 0, crate::widgets::button(tl!("Send Backward")))
                .clicked()
            {
                let _ = self.run_command(
                    "menu.moveGraphic",
                    json!({ "menu": menu.0, "from": index, "to": index.saturating_sub(1) }),
                );
                self.selected_graphic = Some(index.saturating_sub(1));
            }
        });
        ui.horizontal(|ui| {
            crate::properties::prop_label(ui, "");
            if ui.push_button(tl!("Delete")).clicked() {
                let _ = self.remove_selected_graphic();
            }
        });
    }

    /// The layer name of a graphic for the Layers panel ("Image: logo" / "Shape: Ellipse"); a replacement layer
    /// has Encore's `(!)` in front.
    pub(crate) fn graphic_layer_name(&self, graphic: &MenuGraphic) -> String {
        let name = self.graphic_kind_name(graphic);
        if graphic.replacement {
            format!("(!) {name}")
        } else {
            name
        }
    }

    fn graphic_kind_name(&self, graphic: &MenuGraphic) -> String {
        match graphic.kind {
            GraphicKind::Image { asset } => tlf!(
                "Image: {name}",
                name = self
                    .session
                    .project
                    .assets
                    .get(&asset)
                    .map_or_else(|| tl!("(missing)").to_string(), |asset| asset.name.clone())
            ),
            GraphicKind::Shape { shape, .. } => tlf!("Shape: {name}", name = shape_label(shape)),
        }
    }
}

/// The topmost replacement layer (shown and not locked) under the frame point `at`.
fn replacement_layer_at(menu: &Menu, (x, y): (u16, u16)) -> Option<usize> {
    menu.graphics
        .iter()
        .enumerate()
        .rev()
        .find(|(_, graphic)| {
            let drawn = disccraft_project::rotated_bounds(graphic.rect, graphic.orientation.angle);
            graphic.replacement
                && !graphic.hidden
                && !graphic.locked
                && x >= drawn.x
                && y >= drawn.y
                && u32::from(x) < u32::from(drawn.x) + u32::from(drawn.w)
                && u32::from(y) < u32::from(drawn.y) + u32::from(drawn.h)
        })
        .map(|(index, _)| index)
}

/// The size a still of `size` (in the frame's pixels: [`DiscCraftApp::size_on_menu`]) is placed at on a menu of `frame`
/// pixels: its own, made smaller to fit half the frame. One whose size is not known takes a third of the frame.
pub(crate) fn within_half(frame: (u16, u16), size: Option<(f64, f64)>) -> (u16, u16) {
    let Some((width, height)) = size.filter(|(w, h)| *w > 0.0 && *h > 0.0) else {
        return ((frame.0 / 3).max(1), (frame.1 / 3).max(1));
    };
    let scale = (f64::from(frame.0) / 2.0 / width)
        .min(f64::from(frame.1) / 2.0 / height)
        .min(1.0);
    // `as` saturates.
    let side = |length: f64, most: u16| ((length * scale).round() as u16).clamp(1, most.max(1));
    (side(width, frame.0), side(height, frame.1))
}

/// Where a still of `size` (in the frame's pixels: [`DiscCraftApp::size_on_menu`]) goes in a replacement layer at `layer`:
/// as large as fits with its own shape, centred. Without a size it fills the layer.
fn replacement_rect(layer: Rect, size: Option<(f64, f64)>) -> Rect {
    let Some((width, height)) = size.filter(|(w, h)| *w > 0.0 && *h > 0.0) else {
        return layer;
    };
    let scale = (f64::from(layer.w) / width).min(f64::from(layer.h) / height);
    // `as` saturates; the sizes are at most the layer's.
    let w = ((width * scale).round() as u16).clamp(1, layer.w.max(1));
    let h = ((height * scale).round() as u16).clamp(1, layer.h.max(1));
    Rect {
        x: layer.x.saturating_add((layer.w - w) / 2),
        y: layer.y.saturating_add((layer.h - h) / 2),
        w,
        h,
    }
}

#[cfg(test)]
mod replacement_tests {
    use super::replacement_rect;
    use disccraft_project::Rect;

    #[test]
    fn a_still_fits_its_replacement_layer_with_its_own_shape() {
        let layer = Rect {
            x: 100,
            y: 50,
            w: 200,
            h: 200,
        };
        // A wide still: as wide as the layer, centred up and down.
        assert_eq!(
            replacement_rect(layer, Some((400.0, 100.0))),
            Rect {
                x: 100,
                y: 125,
                w: 200,
                h: 50
            }
        );
        // A tall one: as high as the layer, centred across.
        assert_eq!(
            replacement_rect(layer, Some((100.0, 400.0))),
            Rect {
                x: 175,
                y: 50,
                w: 50,
                h: 200
            }
        );
        assert_eq!(replacement_rect(layer, None), layer);
    }
}

#[cfg(test)]
mod drop_tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use crate::app::Selection;
    use crate::i18n::tl;
    use crate::workspace::Panel;
    use disccraft_project::MenuId;
    use serde_json::json;

    /// M6.622: items dragged from the Project panel onto the menu in the viewer: a picture becomes an image layer, a
    /// timeline a button linked to it (named after it), a sound says what can be dropped there.
    #[test]
    fn project_items_dropped_on_the_menu_become_layers_and_buttons() {
        let dir =
            std::env::temp_dir().join(format!("disccraft-canvas-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files = crate::sweep_tests::write_files(&dir, false);
        let (sound, picture) = (&files[1], &files[2]);
        let mut window = crate::ui_test::Window::new();
        let _ = window.run("asset.import", json!({ "path": picture }));
        let _ = window.run("asset.import", json!({ "path": sound }));
        let _ = window.run("timeline.create", json!({ "name": "Feature Film" }));
        let made = window.run("menu.create", json!({ "name": "Drop Target" }));
        let menu = MenuId(made["menu"].as_u64().unwrap());
        window.app.select(Selection::Menu(menu));
        window.app.show_panel(Panel::MenuViewer);
        window.app.show_panel(Panel::Project);
        let _ = window.settle();
        let menu_now = |window: &crate::ui_test::Window| {
            window.app.session.project.menu(menu).unwrap().clone()
        };
        let canvas = |window: &crate::ui_test::Window| {
            let frame = disccraft_project::Rect {
                x: 360,
                y: 240,
                w: 1,
                h: 1,
            };
            window.on_menu_canvas(frame).center()
        };

        let before = menu_now(&window);
        let from = window.text_at("picture.png");
        let _ = window.drag(from, canvas(&window));
        assert_eq!(
            menu_now(&window).graphics.len(),
            before.graphics.len() + 1,
            "{}",
            window.app.status
        );

        let from = window.text_at("Feature Film");
        let _ = window.drag(from, canvas(&window));
        let buttons = menu_now(&window).buttons;
        assert_eq!(
            buttons.len(),
            before.buttons.len() + 1,
            "{}",
            window.app.status
        );
        assert_eq!(buttons.last().unwrap().label, "Feature Film");

        let from = window.text_at("sound.wav");
        let _ = window.drag(from, canvas(&window));
        assert_eq!(
            window.app.status,
            tl!("Drop an image, a timeline, a slideshow or a playlist on the menu")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// M6.1049: a photo placed on a menu, from the Project panel or the Library, or dropped on a replacement layer, has the
/// shape it is seen in, whatever shape the menu's pixels are. It had the frame's shape, or its own counted in pixels that
/// are not square (an NTSC 16:9 menu's are a fifth wider than high).
#[cfg(test)]
#[test]
fn a_photo_on_a_menu_keeps_its_shape() {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use disccraft_project::{DiscKind, VideoStandard};
    use serde_json::json;
    let dir = disccraft_test_support::TempDir::new("photo-on-menu").unwrap();
    let picture = |name: &str, width: u32, height: u32| {
        let path = dir.path().join(name);
        let mut encoder = png::Encoder::new(std::fs::File::create(&path).unwrap(), width, height);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        let data = vec![90; (width * height * 3) as usize];
        writer.write_image_data(&data).unwrap();
        path
    };
    let photos = [
        (picture("wide.png", 3000, 2000), 1.5),
        (picture("tall.png", 1500, 2000), 0.75),
        (picture("small.png", 200, 100), 2.0),
        (picture("long.png", 3000, 400), 7.5),
    ];
    let cases = [
        (VideoStandard::Ntsc, DiscKind::Dvd, "16:9", 16.0 / 9.0),
        (VideoStandard::Ntsc, DiscKind::Dvd, "4:3", 4.0 / 3.0),
        (VideoStandard::Pal, DiscKind::Dvd, "16:9", 16.0 / 9.0),
        (VideoStandard::Pal, DiscKind::Dvd, "4:3", 4.0 / 3.0),
        (VideoStandard::Ntsc, DiscKind::BluRay, "16:9", 16.0 / 9.0),
    ];
    for (standard, kind, aspect, shown) in cases {
        let mut window = crate::ui_test::Window::new();
        window.app.session.project.settings.standard = standard;
        window.app.session.project.settings.kind = kind;
        window.app.session.project.settings.bd_video = disccraft_project::BdVideo::Hd1080p23;
        let frame = disccraft_project::frame_size(&window.app.session.project.settings);
        let menu = window.app.session.project.add_menu(None).unwrap();
        if kind == DiscKind::Dvd {
            let set = json!({ "menu": menu.0, "aspect": aspect });
            let _ = window.run("menu.setAspect", set);
        }
        let seen = |rect: Rect| {
            let part = |length: u16, whole: u16| f64::from(length) / f64::from(whole);
            part(rect.w, frame.0) * shown / part(rect.h, frame.1)
        };
        for (path, own) in &photos {
            let imported = window.run("asset.import", json!({ "path": path }));
            let asset = AssetId(imported["asset"].as_u64().unwrap());
            window.app.place_image_at(menu, asset, None);
            let found = window.app.session.project.menu(menu).unwrap();
            let (index, rect) = (
                found.graphics.len() - 1,
                found.graphics.last().unwrap().rect,
            );
            let what = format!("{path:?} {standard:?} {kind:?} {aspect}: {rect:?}");
            assert!(rect.w <= frame.0 / 2 && rect.h <= frame.1 / 2, "{what}");
            assert!((seen(rect) / own - 1.0).abs() < 0.02, "{what}");
            // As large as it fits, or at its own lines.
            let small = own.to_bits() == 2f64.to_bits();
            let fits = rect.w == frame.0 / 2 || rect.h == frame.1 / 2;
            assert!(if small { rect.h == 100 } else { fits }, "{what}");

            // In a replacement layer: as large as fits there.
            let found = window.app.session.project.menus.get_mut(&menu).unwrap();
            let layer = Rect {
                x: 20,
                y: 30,
                w: 300,
                h: 200,
            };
            found.graphics[index].rect = layer;
            found.graphics[index].replacement = true;
            window.app.replace_layer_image(menu, index, asset);
            let rect = window.app.session.project.menu(menu).unwrap().graphics[index].rect;
            let what = format!("{path:?} {standard:?} {kind:?} {aspect}: {rect:?}");
            assert!(rect.w == layer.w || rect.h == layer.h, "{what}");
            assert!(rect.x >= layer.x && rect.y >= layer.y, "{what}");
            assert!((seen(rect) / own - 1.0).abs() < 0.02, "{what}");
        }
    }
    // One whose file is gone takes a third of the frame, as before.
    assert_eq!(within_half((720, 480), None), (240, 160));
}
