//! Drop-down choices on craft-ui's `Select` (M9.83), the one the other Craft apps show: a field with the picked entry
//! that opens a list of them (keys, type-ahead and the wheel as in every Craft app). In place of egui's `ComboBox`.

use craft_ui::contract::{Bind, Entry, Props as _, Show as _, Sizing};
use craft_ui::pickers::Select;

/// How wide craft-ui draws a field no width is asked for.
const OWN_WIDTH: f32 = 192.0;
/// The narrowest a field gets in a narrow panel.
const LEAST_WIDTH: f32 = 64.0;

/// A choice among options, built and then shown: `Choice::new(name, current).option(value, text)…show(ui)`.
pub(crate) struct Choice<T> {
    /// The accessible name (the field's own label is drawn beside it).
    label: String,
    current: T,
    entries: Vec<Entry<T>>,
    /// The field's width, in points; the widest option's without it.
    width: Option<f32>,
    /// The face for a current value that is none of the options.
    unlisted: Option<String>,
    /// The open list is at least this wide, in points.
    list_width: Option<f32>,
    /// A filter field above the list narrows it as the user types (a long list: fonts).
    searchable: bool,
    /// Salts the field's id (a row shown by a shared function); its place among its siblings without it.
    id_source: Option<egui::IdSalt>,
    enabled: bool,
    /// The field's hover text, given to the field itself (M6.582: one attached to its response afterwards claimed the
    /// field's layer a second time while its list was open, and a debug build stopped).
    tooltip: Option<String>,
}

/// What a shown [`Choice`] gives back.
pub(crate) struct Chosen<T> {
    /// The field's response (for a hover text, or where a pick whip lands).
    pub(crate) response: egui::Response,
    /// The option picked in this pass, when it differs from the current value.
    pub(crate) picked: Option<T>,
}

impl<T: Clone + PartialEq + Send + Sync + 'static> Choice<T> {
    /// A choice named `label` (a field label's colon is left out) with `current` picked.
    pub(crate) fn new(label: impl Into<String>, current: T) -> Self {
        let label: String = label.into();
        Self {
            label: label.trim_end_matches([':', '：']).to_owned(),
            current,
            entries: Vec::new(),
            width: None,
            unlisted: None,
            list_width: None,
            searchable: false,
            id_source: None,
            enabled: true,
            tooltip: None,
        }
    }

    /// An option: `value`, shown as `text`.
    pub(crate) fn option(mut self, value: T, text: impl Into<String>) -> Self {
        self.add(value, text);
        self
    }

    /// The options `(value, text)` in order.
    pub(crate) fn options<S: Into<String>>(
        mut self,
        options: impl IntoIterator<Item = (T, S)>,
    ) -> Self {
        for (value, text) in options {
            self.add(value, text);
        }
        self
    }

    /// Adds an option (in a loop).
    pub(crate) fn add(&mut self, value: T, text: impl Into<String>) {
        self.entries.push(Entry::new(value, text.into()));
    }

    /// Adds an option that is shown but cannot be picked unless `enabled`.
    pub(crate) fn add_enabled(&mut self, value: T, text: impl Into<String>, enabled: bool) {
        self.entries
            .push(Entry::new(value, text.into()).enabled(enabled));
    }

    /// Adds an option as craft-ui's `Entry` (one with a description or with why it cannot be picked).
    pub(crate) fn add_entry(&mut self, entry: Entry<T>) {
        self.entries.push(entry);
    }

    /// Adds a line between the options before and after it.
    pub(crate) fn add_separator(&mut self) {
        self.entries.push(Entry::separator());
    }

    /// The field is `width` points wide.
    pub(crate) fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// The open list is at least `width` points wide.
    pub(crate) fn list_width(mut self, width: f32) -> Self {
        self.list_width = Some(width);
        self
    }

    /// Adds `id_source` to the field's id, so that it keeps its open list and state whatever is shown before it.
    pub(crate) fn id_source(mut self, id_source: impl std::hash::Hash + std::fmt::Debug) -> Self {
        self.id_source = Some(egui::IdSalt::new(id_source));
        self
    }

    /// A filter field above the open list narrows it as the user types.
    pub(crate) fn searchable(mut self) -> Self {
        self.searchable = true;
        self
    }

    /// The field shows `text` while the current value is none of the options.
    pub(crate) fn unlisted(mut self, text: impl Into<String>) -> Self {
        self.unlisted = Some(text.into());
        self
    }

    /// The field takes no input unless `enabled`.
    /// The field's hover text.
    pub(crate) fn tooltip(mut self, text: impl Into<String>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub(crate) fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Shows the field.
    pub(crate) fn show(self, ui: &mut egui::Ui) -> Chosen<T> {
        let Self {
            label,
            current,
            entries,
            width,
            unlisted,
            list_width,
            searchable,
            id_source,
            enabled,
            tooltip,
        } = self;
        // A field in a disabled part of the window is disabled too, as egui's own are.
        let mut select = Select::new(label, Bind::given(current.clone()), &entries)
            .enabled(enabled && ui.is_enabled());
        if let Some(text) = unlisted {
            select = select.unlisted_label(text);
        }
        if let Some(width) = list_width {
            select = select.list_width(width);
        }
        if searchable {
            select = select.searchable();
        }
        if let Some(id_source) = id_source {
            select = select.id_salt(id_source);
        }
        if let Some(text) = tooltip {
            select = select.tooltip(text);
        }
        // M6.1004: no wider than the room the row has left (in a narrow panel its end, with the arrow, lay outside).
        let room = if ui.layout().main_wrap() {
            ui.max_rect().width()
        } else {
            ui.available_width()
        }
        .max(LEAST_WIDTH);
        let width = match width {
            None if room < OWN_WIDTH => Some(room),
            width => width.map(|width| width.min(room)),
        };
        let output = match width {
            Some(width) => {
                let size = egui::vec2(width, ui.spacing().interact_size.y);
                let layout = egui::Layout::left_to_right(egui::Align::Center);
                ui.allocate_ui_with_layout(size, layout, |ui| {
                    ui.set_max_width(width);
                    select.sizing(Sizing::FillWidth).show(ui)
                })
                .inner
            }
            None => select.show(ui),
        };
        let picked = output
            .events
            .committed()
            .cloned()
            .filter(|picked| *picked != current);
        Chosen {
            response: output.response,
            picked,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::Choice;

    /// A choice shows in a window with the UI runtime, as wide as asked, and picks nothing until a person does.
    #[test]
    fn a_choice_shows_at_its_width_and_picks_nothing_by_itself() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut shown = None;
        for _ in 0..3 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let chosen = Choice::new("Size:", 2_u8)
                    .options([(1, "One"), (2, "Two"), (3, "Three")])
                    .width(180.0)
                    .show(ui);
                shown = Some((chosen.response.rect.width(), chosen.picked));
            });
            output.textures_delta.clear();
        }
        let (width, picked) = shown.unwrap();
        assert!((width - 180.0).abs() < 1.0, "{width}");
        assert_eq!(picked, None);
    }

    /// M6.1004: in a row with less room than its width, and than the width it has by itself, a choice ends with the row.
    #[test]
    fn a_choice_is_no_wider_than_its_row() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        for (row, asked, wide) in [
            (400.0, None, super::OWN_WIDTH),
            (400.0, Some(180.0), 180.0),
            (120.0, None, 120.0),
            (120.0, Some(180.0), 120.0),
        ] {
            let mut shown = 0.0;
            for _ in 0..3 {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    ui.set_max_width(row);
                    let mut choice = Choice::new("Size:", 2_u8).options([(1, "One"), (2, "Two")]);
                    if let Some(asked) = asked {
                        choice = choice.width(asked);
                    }
                    shown = choice.show(ui).response.rect.width();
                });
                output.textures_delta.clear();
            }
            assert!((shown - wide).abs() < 1.0, "{row} {asked:?}: {shown}");
        }
    }
}
