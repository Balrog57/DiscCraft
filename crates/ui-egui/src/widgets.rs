//! The Craft apps' controls (craft-ui) in the shapes DiscCraft's panels call them (M9.84): `ui.check(&mut on, text)` in
//! place of egui's `ui.checkbox`, returning egui's `Response` (marked changed when the value changed), so that a hover
//! text, `changed()` and `clicked()` keep working where the panels ask for them.

use craft_behavior::Mixed;
use craft_ui::buttons::Button;
use craft_ui::choice::{Checkbox, Radio, RadioGroup};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};

/// The Craft controls on an egui `Ui`.
pub(crate) trait CraftWidgets {
    /// A check box of `value` labelled `label` (craft-ui's `Checkbox`).
    fn check(&mut self, value: &mut bool, label: impl Into<String>) -> egui::Response;

    /// A check box that also shows a third, mixed state (`None`: neither on nor off); a click makes it on. Returns the
    /// response and the value picked in this pass, if any.
    fn check_mixed(
        &mut self,
        value: Option<bool>,
        label: impl Into<String>,
    ) -> (egui::Response, Option<bool>);

    /// A push button labelled `label` (craft-ui's `Button`), in place of egui's `ui.button`.
    fn push_button(&mut self, label: impl Into<String>) -> egui::Response;

    /// A button that stays pressed while `on` (craft-ui's `ToggleButton`): clicked when a person flips it.
    fn toggle(&mut self, on: bool, label: impl Into<String>) -> egui::Response;

    /// A row of a list, picked while `selected` (craft-ui's quiet `Button` in its selected state), in place of egui's
    /// `selectable_label`: clicked when a person picks it.
    fn list_row(&mut self, selected: bool, label: impl Into<String>) -> egui::Response;

    /// A colour well of `rgb` (0 to 1) named `label` that opens the Craft apps' colour picker (craft-color-ui's
    /// `ColorPopover`), in place of egui's `color_edit_button_rgb`: changed while the colour is being edited.
    fn color_well(&mut self, label: impl Into<String>, rgb: &mut [f32; 3]) -> egui::Response;

    /// [`color_well`](Self::color_well) of 8-bit `rgb`, in place of egui's `color_edit_button_srgb`.
    fn color_well_u8(&mut self, label: impl Into<String>, rgb: &mut [u8; 3]) -> egui::Response;

    /// A line between groups (craft-ui's `Divider`), in place of egui's `separator`: across a column, or up and down
    /// in a row.
    fn divider(&mut self) -> egui::Response;

    /// A link labelled `label` that opens `url` (craft-ui's `Link`), in place of egui's `hyperlink_to`.
    fn web_link(&mut self, label: impl Into<String>, url: &str) -> egui::Response;

    /// A progress bar `fraction` full, or moving while the extent is not known (craft-ui's `Progress`), in place of
    /// egui's `ProgressBar`.
    fn progress(&mut self, fraction: Option<f32>) -> egui::Response;
}

impl CraftWidgets for egui::Ui {
    fn check(&mut self, value: &mut bool, label: impl Into<String>) -> egui::Response {
        let before = *value;
        let enabled = self.is_enabled();
        let output = Checkbox::new(Bind::bound(value))
            .label(label.into())
            .enabled(enabled)
            .show(self);
        let mut response = output.response;
        if *value != before {
            response.mark_changed();
        }
        response
    }

    fn check_mixed(
        &mut self,
        value: Option<bool>,
        label: impl Into<String>,
    ) -> (egui::Response, Option<bool>) {
        let enabled = self.is_enabled();
        let shown = value.map_or(Mixed::Mixed, Mixed::Same);
        let output = Checkbox::new(Bind::given(shown))
            .label(label.into())
            .enabled(enabled)
            .show(self);
        let picked = output
            .events
            .committed()
            .copied()
            .filter(|picked| Some(*picked) != value);
        let mut response = output.response;
        if picked.is_some() {
            response.mark_changed();
        }
        (response, picked)
    }

    fn push_button(&mut self, label: impl Into<String>) -> egui::Response {
        self.add(button(label))
    }

    fn toggle(&mut self, on: bool, label: impl Into<String>) -> egui::Response {
        let enabled = self.is_enabled();
        let output = craft_ui::buttons::ToggleButton::new(label.into(), Bind::given(on))
            .enabled(enabled)
            .show(self);
        let flipped = output.events.committed().is_some_and(|now| *now != on);
        let mut response = output.edit.response;
        if flipped && !response.clicked() {
            response
                .flags
                .insert(egui::response::Flags::FAKE_PRIMARY_CLICKED);
        }
        response
    }

    fn color_well(&mut self, label: impl Into<String>, rgb: &mut [f32; 3]) -> egui::Response {
        use craft_color_ui::ui::{ColorPopover, PickedColor};
        let [r, g, b] = *rgb;
        let shown = PickedColor::rgb(craft_theme::Srgba::rgb(r, g, b));
        let output = ColorPopover::new(label.into(), Bind::given(shown)).show(self);
        let mut response = output.response;
        if let Some(picked) = output.events.value() {
            let next = [picked.color.r, picked.color.g, picked.color.b]
                .map(|channel| channel.clamp(0.0, 1.0));
            if next != *rgb {
                *rgb = next;
                response.mark_changed();
            }
        }
        response
    }

    fn color_well_u8(&mut self, label: impl Into<String>, rgb: &mut [u8; 3]) -> egui::Response {
        let mut unit = rgb.map(|channel| f32::from(channel) / 255.0);
        let response = self.color_well(label, &mut unit);
        if response.changed() {
            *rgb = unit.map(|channel| (channel * 255.0).round().clamp(0.0, 255.0) as u8);
        }
        response
    }

    fn divider(&mut self) -> egui::Response {
        use craft_ui::display::Divider;
        if self.layout().main_dir().is_horizontal() {
            Divider::vertical().show(self)
        } else {
            Divider::horizontal().show(self)
        }
    }

    fn web_link(&mut self, label: impl Into<String>, url: &str) -> egui::Response {
        craft_ui::buttons::Link::new(label.into())
            .url(url)
            .show(self)
            .response
    }

    fn progress(&mut self, fraction: Option<f32>) -> egui::Response {
        use craft_ui::display::Progress;
        let bar = match fraction {
            Some(fraction) => Progress::new(fraction),
            None => Progress::indeterminate(),
        };
        bar.sizing(craft_ui::contract::Sizing::FillWidth).show(self)
    }

    fn list_row(&mut self, selected: bool, label: impl Into<String>) -> egui::Response {
        let enabled = self.is_enabled();
        let output = Button::new(label.into())
            .variant(craft_theme::Variant::GHOST)
            .selected(selected)
            .align(craft_ui::primitives::HAlign::Start)
            .enabled(enabled)
            .sizing(craft_ui::contract::Sizing::FillWidth)
            .show(self);
        let clicked = output.clicked();
        let mut response = output.response;
        if clicked && !response.clicked() {
            response
                .flags
                .insert(egui::response::Flags::FAKE_PRIMARY_CLICKED);
        }
        response
    }
}

/// The Craft apps' tooltips on egui's responses (craft-ui's `tooltip::attach`: the same delay, grace and place as a
/// Craft control's), in place of egui's `on_hover_text`.
pub(crate) trait CraftTips: Sized {
    /// `text` while the pointer rests on it or it has the keyboard, when it is enabled.
    fn tip(self, text: impl Into<String>) -> Self;

    /// `text` while the pointer rests on it, when it is disabled (why it cannot be used).
    fn disabled_tip(self, text: impl Into<String>) -> Self;

    /// `text` at the pointer while it rests on it (a canvas naming what is under the pointer).
    fn tip_at_pointer(self, text: impl Into<String>) -> Self;

    /// `text` at the pointer at once while the pointer is over it (a name beside something being dragged).
    fn tip_now_at_pointer(self, text: impl Into<String>) -> Self;
}

impl CraftTips for egui::Response {
    fn tip(self, text: impl Into<String>) -> Self {
        if self.enabled() {
            let text = text.into();
            describe(&self, &text);
            attach_tip(&self, &craft_ui::contract::Tooltip::from(text), false);
        }
        self
    }

    fn disabled_tip(self, text: impl Into<String>) -> Self {
        if !self.enabled() {
            let text = text.into();
            describe(&self, &text);
            // A disabled widget is never hovered in egui: the pointer over it is.
            attach_tip(&self, &craft_ui::contract::Tooltip::from(text), true);
        }
        self
    }

    fn tip_at_pointer(self, text: impl Into<String>) -> Self {
        use craft_ui::contract::{TooltipAt, TooltipSpec};
        attach_tip(
            &self,
            &TooltipSpec::new(text.into()).at(TooltipAt::Pointer).into(),
            false,
        );
        self
    }

    fn tip_now_at_pointer(self, text: impl Into<String>) -> Self {
        use craft_ui::contract::{TooltipAt, TooltipSpec, TooltipWhen};
        // Not hovered in egui while something else is dragged over it: the pointer is over it.
        attach_tip(
            &self,
            &TooltipSpec::new(text.into())
                .at(TooltipAt::Pointer)
                .when(TooltipWhen::Now)
                .into(),
            true,
        );
        self
    }
}

/// M6.597: the tip is the control's accessible description, read with its name. The tip shows under an id of its own
/// ([`attach_tip`]), so the tip's text no longer describes the control while it shows; and a description that is
/// there all the time also reaches a reader that never rests on the control. One the control has already is kept.
fn describe(response: &egui::Response, text: &str) {
    let _ = response.ctx.accesskit_node_builder(response.id, |node| {
        if node.description().is_none() {
            node.set_description(text);
        }
    });
}

/// Shows `tooltip` for `response` (craft-ui's `tooltip::attach`) under an id of the tip's own. A Craft control keeps
/// its own tooltip under its id, and a second one there opened the same memory twice in a pass: debug builds stopped
/// with "an id is the base of two open stages in one pass" as soon as the pointer rested on a Craft button or field
/// with a tip (M6.594, since the craft-libs of M9.99). The widget's keyboard focus, and the pointer over it when
/// `pointer_counts` (a disabled widget, or one something is dragged over), count as the hover the tip waits for.
fn attach_tip(
    response: &egui::Response,
    tooltip: &craft_ui::contract::Tooltip,
    pointer_counts: bool,
) {
    let mut tipped = response.clone();
    tipped.id = response.id.with("disccraft tip");
    if response.has_focus() || (pointer_counts && response.contains_pointer()) {
        tipped.flags.insert(egui::response::Flags::HOVERED);
    }
    craft_ui::contract::tooltip::attach(&tipped, tooltip);
}

/// A heading that folds what is under it (craft-ui's `Disclosure` before the heading), in place of egui's
/// `CollapsingHeader` where a whole section would be too much (a row of a table). `id_salt` keeps the open state for
/// the session; it starts as `open`.
pub(crate) fn fold<R>(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    heading: impl Into<egui::WidgetText>,
    (open, forced): (bool, Option<bool>),
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let id = ui.make_persistent_id(id_salt).with("fold");
    let heading: egui::WidgetText = heading.into();
    if ui.layout().is_vertical() {
        fold_column(ui, id, heading, (open, forced), body)
    } else {
        // M6.601: a row (a cell of a table lays out across) gets a column for the heading and the body under it;
        // egui indents only a column, and panicked here ("You can only indent vertical layouts").
        ui.vertical(|ui| fold_column(ui, id, heading, (open, forced), body))
            .inner
    }
}

/// [`fold`] in a column.
fn fold_column<R>(
    ui: &mut egui::Ui,
    id: egui::Id,
    heading: egui::WidgetText,
    (open, forced): (bool, Option<bool>),
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let mut shown = forced.unwrap_or_else(|| ui.data_mut(|data| *data.get_temp_mut_or(id, open)));
    let name = heading.text().to_owned();
    ui.horizontal(|ui| {
        let _ = craft_ui::controls::disclosure::Disclosure::new(Bind::bound(&mut shown))
            .label(name)
            .enabled(ui.is_enabled())
            .show(ui);
        if ui
            .add(egui::Label::new(heading).sense(egui::Sense::click()))
            .clicked()
        {
            shown = !shown;
        }
    });
    ui.data_mut(|data| data.insert_temp(id, shown));
    shown.then(|| ui.indent(id.with("body"), body).inner)
}

/// A row of segments over `current` (craft-ui's `Segmented`): a sheet's tabs, or one of a few looks. Returns the value
/// picked in this pass, when it differs.
pub(crate) fn segmented<T: Clone + PartialEq + Send + Sync + 'static, S: Into<String>>(
    ui: &mut egui::Ui,
    label: &str,
    current: T,
    options: impl IntoIterator<Item = (T, S)>,
) -> Option<T> {
    let entries: Vec<craft_ui::contract::Entry<T>> = options
        .into_iter()
        .map(|(value, text)| craft_ui::contract::Entry::new(value, text.into()))
        .collect();
    let enabled = ui.is_enabled();
    let output =
        craft_ui::choice::Segmented::new(label.to_owned(), Bind::given(current.clone()), &entries)
            .enabled(enabled)
            .show(ui);
    output
        .events
        .committed()
        .cloned()
        .filter(|picked| *picked != current)
}

/// A push button as the Craft apps draw it ([`button`]); `ui.add` shows it (also with `ui.add_enabled`).
pub(crate) struct CraftButton {
    label: String,
    variant: Option<craft_theme::Variant>,
    /// The button is at least this big (a toolbar's or a panel's buttons of one size).
    min_size: Option<egui::Vec2>,
    /// The small control size (a row's own buttons: a list's Delete).
    small: bool,
}

/// A push button labelled `label`, for `ui.add(…)` in place of egui's `Button::new`.
pub(crate) fn button(label: impl Into<String>) -> CraftButton {
    CraftButton {
        label: label.into(),
        variant: None,
        min_size: None,
        small: false,
    }
}

impl CraftButton {
    /// The button that answers a dialog by default (OK, Yes): filled with the accent.
    pub(crate) fn primary(mut self) -> Self {
        self.variant = Some(craft_theme::Variant::PRIMARY);
        self
    }

    /// The small control size.
    pub(crate) fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// The button is at least `size` big.
    pub(crate) fn min_size(mut self, size: egui::Vec2) -> Self {
        self.min_size = Some(size);
        self
    }

    /// A dialog's other answers (Cancel, No): an outline.
    pub(crate) fn secondary(mut self) -> Self {
        self.variant = Some(craft_theme::Variant::SECONDARY);
        self
    }
}

impl egui::Widget for CraftButton {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let enabled = ui.is_enabled();
        let mut button = Button::new(self.label).enabled(enabled);
        if let Some(variant) = self.variant {
            button = button.variant(variant);
        }
        if self.small {
            button = button.size(craft_theme::ControlSize::Sm);
        }
        let output = match self.min_size {
            Some(size) => {
                let layout = egui::Layout::left_to_right(egui::Align::Center);
                ui.allocate_ui_with_layout(size, layout, |ui| {
                    ui.set_min_size(size);
                    button
                        .sizing(craft_ui::contract::Sizing::FillWidth)
                        .show(ui)
                })
                .inner
            }
            None => button.show(ui),
        };
        // A press of Enter or Space on the focused button counts as its click, as egui's own buttons count it.
        let clicked = output.clicked();
        let mut response = output.response;
        if clicked && !response.clicked() {
            response
                .flags
                .insert(egui::response::Flags::FAKE_PRIMARY_CLICKED);
        }
        response
    }
}

/// A group of radio buttons named `label` over `current` (craft-ui's `RadioGroup`: one Tab stop, the arrow keys move
/// through it): `body` lays the group's radios out ([`radio`]) among whatever else it shows (it may run more than
/// once in a pass, as a container's body does). Returns the value
/// picked in this pass, when it differs.
pub(crate) fn radio_group<T: Clone + PartialEq + Send + Sync + 'static>(
    ui: &mut egui::Ui,
    label: &str,
    current: T,
    mut body: impl FnMut(&mut egui::Ui),
) -> Option<T> {
    let enabled = ui.is_enabled();
    let group = RadioGroup::new(label.to_owned(), Bind::given(current.clone()))
        .enabled(enabled)
        .show(ui, |ui, _| body(ui));
    group
        .output
        .events
        .committed()
        .cloned()
        .filter(|picked| *picked != current)
}

/// A radio of the group around it ([`radio_group`]) standing for `value`, labelled `text`.
pub(crate) fn radio<T: Clone + PartialEq + Send + Sync + 'static>(
    ui: &mut egui::Ui,
    value: T,
    text: impl Into<String>,
) -> egui::Response {
    let enabled = ui.is_enabled();
    Radio::new(value)
        .label(text.into())
        .enabled(enabled)
        .show(ui)
}

/// A number field as the Craft apps draw it (craft-ui's `NumberField`: typed, stepped with the arrow keys or the wheel,
/// scrubbed), in the shape of egui's `DragValue`: `ui.add(Number::new(&mut value).range(0..=100).suffix(" %"))`.
/// The response is changed whenever the value moves; while it is being scrubbed it is `dragged()`, and the edit that
/// ends it (Enter, leaving the field, the end of a scrub, an arrow step) is `drag_stopped()`, so that a panel can
/// preview the moving value and commit the last.
pub(crate) struct Number<'a, N: egui::emath::Numeric> {
    value: &'a mut N,
    label: String,
    range: Option<std::ops::RangeInclusive<N>>,
    speed: Option<f64>,
    unit: Option<String>,
    decimals: Option<usize>,
    /// 0 stands for automatic: the field shows the Craft apps' "Auto", and an emptied field is 0.
    zero_is_auto: bool,
}

impl<'a, N: egui::emath::Numeric> Number<'a, N> {
    /// A field over `value`.
    pub(crate) fn new(value: &'a mut N) -> Self {
        Self {
            value,
            label: String::new(),
            range: None,
            speed: None,
            unit: None,
            decimals: None,
            zero_is_auto: false,
        }
    }

    /// 0 stands for automatic (shown as the Craft apps' "Auto"; an emptied field is 0).
    pub(crate) fn zero_is_auto(mut self) -> Self {
        self.zero_is_auto = true;
        self
    }

    /// The field's accessible name.
    pub(crate) fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// The values the field keeps to.
    pub(crate) fn range(mut self, range: std::ops::RangeInclusive<N>) -> Self {
        self.range = Some(range);
        self
    }

    /// The change per point of a scrub (egui's drag speed); an arrow step is the same, at least 1 for a whole number.
    pub(crate) fn speed(mut self, speed: impl Into<f64>) -> Self {
        self.speed = Some(speed.into());
        self
    }

    /// The unit shown after the number (`" %"`, `" Mbps"`; the space before it is the field's own).
    pub(crate) fn suffix(mut self, unit: impl Into<String>) -> Self {
        self.unit = Some(unit.into().trim().to_owned());
        self
    }

    /// Exactly this many decimals.
    pub(crate) fn fixed_decimals(mut self, decimals: usize) -> Self {
        self.decimals = Some(decimals);
        self
    }
}

impl<N: egui::emath::Numeric> egui::Widget for Number<'_, N> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        use craft_ui::text::NumberField;
        let enabled = ui.is_enabled();
        let current = self.value.to_f64();
        let shown = (!(self.zero_is_auto && current == 0.0)).then_some(current);
        // An accessible name for every field (M6.582, as `Text`'s): its own, else "Value".
        let label = if self.label.trim().is_empty() {
            crate::i18n::tl!("Value").to_owned()
        } else {
            self.label
        };
        let mut field = NumberField::new(label, Bind::given(shown))
            .enabled(enabled)
            .automatic(self.zero_is_auto);
        if let Some(range) = &self.range {
            field = field.range(range.start().to_f64()..=range.end().to_f64());
        }
        let whole = N::INTEGRAL;
        let speed = self.speed.unwrap_or(1.0);
        field = field
            .step(if whole { speed.max(1.0).round() } else { speed })
            .scrub_step(speed);
        if let Some(unit) = self.unit.filter(|unit| !unit.is_empty()) {
            field = field.unit(unit);
        }
        if let Some(decimals) = self.decimals {
            field = field.fixed_decimals(decimals);
        } else if whole {
            field = field.commit_decimals(0);
        }
        let output = field.show(ui);
        let edit = output.edit;
        // M6.595: as a text field's ([`Text::show`]).
        if edit.submitted {
            release_keyboard(ui.ctx());
        }
        let has_focus = craft_ui::runtime::focus::has(ui.ctx(), edit.response.id);
        note_field(
            ui.ctx(),
            edit.response.id,
            has_focus,
            edit.value_text.as_deref(),
            edit.events.committed().is_some(),
        );
        let mut response = edit.response;
        let next = match edit.events.value().copied() {
            // An emptied automatic field: 0.
            Some(None) if self.zero_is_auto => Some(0.0),
            next => next.flatten(),
        };
        if let Some(next) = next.filter(|next| next.is_finite()) {
            let mut next = N::from_f64(next);
            if let Some(range) = &self.range {
                next = clamp(next, range);
            }
            if next != *self.value {
                *self.value = next;
                response.mark_changed();
            }
            if edit.events.committed().is_some() {
                response.flags.insert(egui::response::Flags::DRAG_STOPPED);
            } else {
                response.flags.insert(egui::response::Flags::DRAGGED);
            }
        }
        response
    }
}

/// M6.595: the field that has the keyboard gives it up (after Enter committed it). Ctrl+Z / Ctrl+Y are the window's
/// Undo / Redo again, as Encore's panels have them once a field's edit is done: the field kept its own undo of the
/// typing it had already committed, so Ctrl+Z put the old text back into the field and left the project as it was (a
/// tester, 2026-12-02: "Ctrl+Z does nothing; Edit ▸ Undo works").
fn release_keyboard(ctx: &egui::Context) {
    ctx.memory_mut(|memory| {
        if let Some(focused) = memory.focused() {
            memory.surrender_focus(focused);
        }
    });
}

/// M6.596: the field that has the keyboard and the text it showed when it took it or last committed.
#[derive(Clone, Debug, Default)]
struct FieldBaseline {
    id: Option<egui::Id>,
    text: String,
}

/// M6.596: in pass `pass`, the field `id` had the keyboard and showed nothing typed since it took it or last
/// committed ([`clean_field_has_keys`]).
#[derive(Clone, Copy, Debug)]
struct CleanField {
    id: egui::Id,
    pass: u64,
}

fn baseline_key() -> egui::Id {
    egui::Id::unique("disccraft field baseline")
}

fn clean_key() -> egui::Id {
    egui::Id::unique("disccraft clean field")
}

/// M6.596: notes a text or number field's pass: the text it shows (`shown`) against the one it took the keyboard with
/// or last committed.
fn note_field(
    ctx: &egui::Context,
    id: egui::Id,
    has_focus: bool,
    shown: Option<&str>,
    committed: bool,
) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| {
        let base = data.get_temp_mut_or_default::<FieldBaseline>(baseline_key());
        let Some(shown) = shown.filter(|_| has_focus) else {
            if base.id == Some(id) {
                *base = FieldBaseline::default();
            }
            return;
        };
        if base.id != Some(id) || committed {
            base.id = Some(id);
            shown.clone_into(&mut base.text);
        }
        if base.text == shown {
            data.insert_temp(clean_key(), CleanField { id, pass });
        }
    });
}

/// M6.596: whether the keyboard is on a text or number field that holds nothing typed since it took the keyboard or
/// last committed (a field Tab moved to after committing the one before). Ctrl+Z and Ctrl+Shift+Z are the window's
/// Undo and Redo then, as in Encore's panels: the field has no typing of its own to take back.
pub(crate) fn clean_field_has_keys(ctx: &egui::Context) -> bool {
    let Some(clean) = ctx.data(|data| data.get_temp::<CleanField>(clean_key())) else {
        return false;
    };
    // Noted in this pass or the one before (shortcuts are read before the panels draw).
    clean.pass + 1 >= ctx.cumulative_pass_nr() && craft_ui::runtime::focus::has(ctx, clean.id)
}

/// `value` kept to `range`.
fn clamp<N: egui::emath::Numeric>(value: N, range: &std::ops::RangeInclusive<N>) -> N {
    if value < *range.start() {
        *range.start()
    } else if value > *range.end() {
        *range.end()
    } else {
        value
    }
}

/// A text field as the Craft apps draw it (craft-ui's `TextField`), in the shape of egui's `TextEdit`:
/// `Text::singleline(&mut text).desired_width(200.0)`, shown with `ui.add(..)` (an egui `Response`, changed as the
/// text changes) or with [`Text::show`] for what egui reads from the focus: [`TextOut::submitted`] (Enter),
/// [`TextOut::lost_focus`] and [`TextOut::escaped`]. The text follows every keystroke.
pub(crate) struct Text<'a> {
    value: &'a mut String,
    label: String,
    lines: Option<usize>,
    width: Option<f32>,
    limit: Option<usize>,
    hint: Option<String>,
    id_source: Option<egui::IdSalt>,
    focus: Option<craft_ui::runtime::focus::FocusRequest>,
    select_on_focus: bool,
    enabled: bool,
    /// What the edit is of (M6.593: craft-ui's edit target): a change drops a draft rather than commit it to another.
    target: Option<egui::IdSalt>,
}

/// What a shown [`Text`] gives back; it reads as the field's `Response` too.
pub(crate) struct TextOut {
    /// The field's response.
    pub(crate) response: egui::Response,
    submitted: bool,
    lost_focus: bool,
    escaped: bool,
    has_focus: bool,
    committed: bool,
}

impl TextOut {
    /// The field (its text) has the keyboard after this pass: a focus asked for has been given.
    pub(crate) fn has_focus(&self) -> bool {
        self.has_focus
    }

    /// Enter was pressed in the field this pass.
    pub(crate) fn submitted(&self) -> bool {
        self.submitted
    }

    /// The field's text lost the keyboard this pass (a click elsewhere, Tab, Enter).
    pub(crate) fn lost_focus(&self) -> bool {
        self.lost_focus || self.submitted
    }

    /// The edit was abandoned with Escape (the text is back as it was).
    pub(crate) fn escaped(&self) -> bool {
        self.escaped
    }

    /// M6.593: an edit ended with its text this pass: Enter, Tab, a click elsewhere (craft-ui commits a typing run
    /// in the pass of the click, before the field reports losing the keyboard in the next) or an Escape that keeps
    /// the text. A field that takes what is typed (a name, a button's text) acts on this, not on Enter alone: a name
    /// typed and left with a click was lost (a tester, 2026-12-02).
    pub(crate) fn committed(&self) -> bool {
        self.committed
    }
}

impl std::ops::Deref for TextOut {
    type Target = egui::Response;

    fn deref(&self) -> &egui::Response {
        &self.response
    }
}

impl<'a> Text<'a> {
    /// A one-line field over `value`.
    pub(crate) fn singleline(value: &'a mut String) -> Self {
        Self {
            value,
            label: String::new(),
            lines: None,
            width: None,
            limit: None,
            hint: None,
            id_source: None,
            focus: None,
            select_on_focus: false,
            enabled: true,
            target: None,
        }
    }

    /// A field of several lines over `value`.
    pub(crate) fn multiline(value: &'a mut String) -> Self {
        let mut text = Self::singleline(value);
        text.lines = Some(4);
        text
    }

    /// The field's accessible name.
    pub(crate) fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// The field is `width` points wide (`f32::INFINITY`: as wide as there is room).
    pub(crate) fn desired_width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// A multi-line field shows `rows` lines.
    pub(crate) fn desired_rows(mut self, rows: usize) -> Self {
        self.lines = Some(rows.max(1));
        self
    }

    /// At most `limit` characters.
    pub(crate) fn char_limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Shown, muted, while the field is empty.
    pub(crate) fn hint_text(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Adds `id_source` to the field's id (fields of one shape in a list).
    pub(crate) fn id_source(mut self, id_source: impl std::hash::Hash + std::fmt::Debug) -> Self {
        self.id_source = Some(egui::IdSalt::new(id_source));
        self
    }

    /// The field takes the keyboard (`take`), as egui's `request_focus` gives it. A field shown for the first time
    /// may not take it in that pass (a dialog that opens): ask again until [`TextOut::has_focus`].
    pub(crate) fn request_focus(mut self, take: bool) -> Self {
        if take {
            self.focus = Some(craft_ui::runtime::focus::FocusRequest::Take);
        }
        self
    }

    /// The field takes the keyboard whenever nothing has it (a dialog's one field).
    pub(crate) fn focus_when_none(mut self) -> Self {
        self.focus = Some(craft_ui::runtime::focus::FocusRequest::WhenNone);
        self
    }

    /// The whole text is selected when the field takes the keyboard, ready to be typed over.
    pub(crate) fn select_on_focus(mut self) -> Self {
        self.select_on_focus = true;
        self
    }

    /// The field takes no input unless `enabled`.
    pub(crate) fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The field edits `key` (an item, a button): when it changes, a draft typed for the one before is dropped,
    /// never committed to the new one (M6.593, craft-ui's `edit_target`).
    pub(crate) fn edit_target(mut self, key: impl std::hash::Hash + std::fmt::Debug) -> Self {
        self.target = Some(egui::IdSalt::new(key));
        self
    }

    /// Shows the field.
    pub(crate) fn show(self, ui: &mut egui::Ui) -> TextOut {
        use craft_ui::text::TextField;
        let enabled = self.enabled && ui.is_enabled();
        // Every field has an accessible name (M6.582: craft-ui warns of an unnamed one each pass, ten thousand log
        // lines in two minutes): its own, else its hint, else "Text".
        let label = if self.label.trim().is_empty() {
            self.hint
                .clone()
                .filter(|hint| !hint.trim().is_empty())
                .unwrap_or_else(|| crate::i18n::tl!("Text").to_owned())
        } else {
            self.label
        };
        let mut field = TextField::new(label, Bind::given(self.value.clone())).enabled(enabled);
        // Enter submits a one-line field; in one of several lines it starts a new line.
        if self.lines.is_none() {
            field = field.submits();
        }
        if let Some(lines) = self.lines {
            field = field.lines(lines);
        }
        if let Some(limit) = self.limit {
            field = field.limit(limit);
        }
        if let Some(hint) = self.hint {
            field = field.placeholder(hint);
        }
        if let Some(id_source) = self.id_source {
            field = field.id_salt(id_source);
        }
        if let Some(focus) = self.focus {
            field = field.request_focus(focus);
        }
        if self.select_on_focus {
            field = field.select_on_focus();
        }
        if let Some(target) = self.target {
            field = field.edit_target(target);
        }
        let edit = match self.width {
            Some(width) if width.is_finite() => {
                let size = egui::vec2(width, ui.spacing().interact_size.y);
                let layout = egui::Layout::left_to_right(egui::Align::Center);
                ui.allocate_ui_with_layout(size, layout, |ui| {
                    ui.set_max_width(width);
                    field.sizing(craft_ui::contract::Sizing::FillWidth).show(ui)
                })
                .inner
            }
            Some(_) => field.sizing(craft_ui::contract::Sizing::FillWidth).show(ui),
            None => field.show(ui),
        };
        let mut response = edit.response;
        if let Some(text) = edit.events.value()
            && *text != *self.value
        {
            self.value.clone_from(text);
            response.mark_changed();
        }
        // M6.595: Enter commits a one-line field and hands the keyboard back, so that Ctrl+Z after it undoes the change
        // and not the typing still held by the field.
        if edit.submitted && self.lines.is_none() {
            release_keyboard(ui.ctx());
            // M6.618: and the Enter is the field's alone. The field gives the keyboard up in this pass, so a later
            // part of the window took the same Enter too (an open preview's remote pressed its highlighted button).
            let _ =
                ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        }
        let has_focus = craft_ui::runtime::focus::has(ui.ctx(), response.id);
        let shown = edit
            .shown
            .as_ref()
            .and_then(|shown| shown.same())
            .map(|text| text.as_str());
        note_field(
            ui.ctx(),
            response.id,
            has_focus,
            shown,
            edit.events.committed().is_some(),
        );
        TextOut {
            response,
            submitted: edit.submitted,
            lost_focus: edit.text_lost_focus,
            escaped: edit.escaped,
            has_focus,
            committed: edit.events.committed().is_some(),
        }
    }
}

impl egui::Widget for Text<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        self.show(ui).response
    }
}

/// A context menu of `opener` (craft-ui's `Menu::context`: it opens on a secondary click, at the pointer, and gives the
/// keyboard back when it closes), in place of egui's `response.context_menu`. `body` shows its rows with
/// [`CraftMenuRows`] and [`submenu`]; a row that runs closes the menu.
pub(crate) fn context_menu(
    ui: &mut egui::Ui,
    opener: &egui::Response,
    label: &str,
    mut body: impl FnMut(&mut egui::Ui),
) {
    let _ = craft_ui::menu::Menu::context(label.to_owned(), opener).show(ui, |ui, _| body(ui));
}

/// A button labelled `label` that opens a menu of `body`'s rows below it (craft-ui's `Menu` opened by the button), in
/// place of egui's `ui.menu_button` on a panel. Returns the button's response.
pub(crate) fn menu_button(
    ui: &mut egui::Ui,
    label: impl Into<String>,
    mut body: impl FnMut(&mut egui::Ui),
) -> egui::Response {
    let label = label.into();
    // A glyph's button (▶, ▾) is the small one, as wide as its glyph.
    let opener = if label.chars().count() <= 2 {
        ui.add(button(label.clone()).small())
    } else {
        ui.push_button(label.clone())
    };
    let _ = craft_ui::menu::Menu::new(label)
        .opened_by(&opener, craft_ui::contract::overlay::Trigger::Click)
        .show(ui, |ui, _| body(ui));
    opener
}

/// A menu of `body`'s rows hanging from `opener` (a button the caller drew), opened by its click.
pub(crate) fn popup_menu(
    ui: &mut egui::Ui,
    opener: &egui::Response,
    label: impl Into<String>,
    mut body: impl FnMut(&mut egui::Ui),
) {
    let _ = craft_ui::menu::Menu::new(label.into())
        .opened_by(opener, craft_ui::contract::overlay::Trigger::Click)
        .show(ui, |ui, _| body(ui));
}

/// A menu of `body`'s rows at `anchor` (a point or rect in `opener`'s layer), open while `open` is true: one the
/// caller opens itself (a tab's right-click, a tab's ▼). The menu writes `false` to `open` when it closes (a row ran,
/// Escape, a press outside).
pub(crate) fn anchored_menu(
    ui: &mut egui::Ui,
    opener: &egui::Response,
    anchor: craft_ui::contract::overlay::Anchor,
    open: &mut bool,
    label: impl Into<String>,
    mut body: impl FnMut(&mut egui::Ui),
) {
    let _ = craft_ui::menu::Menu::new(label.into())
        .opened_by(opener, craft_ui::contract::overlay::Trigger::Manual)
        .anchor(anchor)
        .open(Bind::bound(open))
        .show(ui, |ui, _| body(ui));
}

/// A row of a menu body that opens a submenu of `body`'s rows (craft-ui's `Menu::submenu_row`), in place of egui's
/// `ui.menu_button` inside a menu.
pub(crate) fn submenu(
    ui: &mut egui::Ui,
    label: impl Into<String>,
    mut body: impl FnMut(&mut egui::Ui),
) {
    let _ = craft_ui::menu::Menu::submenu_row(ui, label.into(), |ui, _| body(ui));
}

/// The rows of a Craft menu body (craft-ui's `MenuItem`), each an egui `Response` that is clicked when the row runs.
pub(crate) trait CraftMenuRows {
    /// A row labelled `label`, in place of egui's `ui.button` in a menu.
    fn menu_item(&mut self, label: impl Into<String>) -> egui::Response;

    /// A row that runs only when `enabled`, in place of `ui.add_enabled(enabled, Button::new(..))` in a menu.
    fn menu_item_enabled(&mut self, enabled: bool, label: impl Into<String>) -> egui::Response;

    /// A row with a check mark while `checked`, in place of egui's `ui.selectable_label` in a menu.
    fn menu_check(&mut self, checked: bool, label: impl Into<String>) -> egui::Response;
}

impl CraftMenuRows for egui::Ui {
    fn menu_item(&mut self, label: impl Into<String>) -> egui::Response {
        self.menu_item_enabled(true, label)
    }

    fn menu_item_enabled(&mut self, enabled: bool, label: impl Into<String>) -> egui::Response {
        let enabled = enabled && self.is_enabled();
        let output = craft_ui::menu::MenuItem::new(label.into())
            .enabled(enabled)
            .show(self);
        ran_as_clicked(output)
    }

    fn menu_check(&mut self, checked: bool, label: impl Into<String>) -> egui::Response {
        let enabled = self.is_enabled();
        let output = craft_ui::menu::MenuItem::new(label.into())
            .check(checked)
            .enabled(enabled)
            .show(self);
        ran_as_clicked(output)
    }
}

/// A menu row's response, clicked when the row ran (a click, Enter or Space, its letter).
fn ran_as_clicked(output: craft_ui::menu::MenuItemOutput) -> egui::Response {
    let mut response = output.response;
    if output.ran && !response.clicked() {
        response
            .flags
            .insert(egui::response::Flags::FAKE_PRIMARY_CLICKED);
    }
    if !output.ran && response.clicked() {
        response.flags.remove(egui::response::Flags::CLICKED);
    }
    response
}

/// What a shown [`dialog`] answers in this pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DialogAnswer {
    /// Still open.
    Open,
    /// The footer button at this index (in the order given) was pressed, or the default one by Enter.
    Picked(usize),
    /// Closed without an answer: Escape, the close action.
    Closed,
}

/// A dialog as the Craft apps show it (craft-ui's `Dialog`), in place of egui's `Modal` and `Window`: a title band
/// with the close action, the body, the footer's buttons in the platform's order (Windows: the accepting one first),
/// Enter for the accepting button and Escape to close, the keyboard focus trapped inside and starting on the first
/// field. `area` names it for the manual's capture script (`"area": …`), as egui's area of the dialog did.
pub(crate) fn dialog<'a>(area: &'a str, title: impl Into<String>) -> CraftDialog<'a> {
    CraftDialog {
        area,
        title: title.into(),
        note: None,
        buttons: Vec::new(),
        size: None,
        modeless: false,
        side: false,
        footer: None,
    }
}

/// A dialog being set up ([`dialog`]).
pub(crate) struct CraftDialog<'a> {
    area: &'a str,
    title: String,
    note: Option<String>,
    buttons: Vec<craft_ui::sections::FooterButton>,
    size: Option<(egui::Vec2, egui::Vec2)>,
    modeless: bool,
    side: bool,
    footer: Option<Box<dyn FnMut(&mut egui::Ui) + 'a>>,
}

impl<'a> CraftDialog<'a> {
    /// A muted note after the title (the version after the product's name).
    pub(crate) fn title_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// A footer button: [`DialogAnswer::Picked`] gives its index in the order the buttons were added.
    pub(crate) fn button(self, label: &str, role: craft_ui::sections::DialogRole) -> Self {
        self.button_if(label, role, true)
    }

    /// A footer button that takes no click, Enter or letter while `enabled` is false.
    pub(crate) fn button_if(
        mut self,
        label: &str,
        role: craft_ui::sections::DialogRole,
        enabled: bool,
    ) -> Self {
        self.buttons
            .push(craft_ui::sections::FooterButton::new(label.to_owned(), role).enabled(enabled));
        self
    }

    /// A footer button made by the caller (one that stays open, with a tooltip).
    pub(crate) fn footer_button(mut self, button: craft_ui::sections::FooterButton) -> Self {
        self.buttons.push(button);
        self
    }

    /// The user resizes it by its edges, from `size` down to `min`; the size is kept for the session.
    pub(crate) fn resizable(mut self, size: egui::Vec2, min: egui::Vec2) -> Self {
        self.size = Some((size, min));
        self
    }

    /// A tool window that leaves the rest of the window usable (egui's `Window`): no backdrop, input below goes on.
    pub(crate) fn modeless(mut self) -> Self {
        self.modeless = true;
        self
    }

    /// The buttons in a column at the end edge beside the body, the footer's content under them (Encore's effect
    /// dialogs: OK, Cancel and Preview on the right).
    pub(crate) fn side_buttons(mut self) -> Self {
        self.side = true;
        self
    }

    /// What stands at the start of the footer's line, before the buttons (a Reset, a note).
    pub(crate) fn footer(mut self, content: impl FnMut(&mut egui::Ui) + 'a) -> Self {
        self.footer = Some(Box::new(content));
        self
    }

    /// Shows the dialog this pass with `body` inside.
    pub(crate) fn show(
        self,
        ui: &mut egui::Ui,
        mut body: impl FnMut(&mut egui::Ui),
    ) -> DialogAnswer {
        use craft_ui::dialog::Dialog;
        let CraftDialog {
            area,
            title,
            note,
            buttons,
            size,
            modeless,
            side,
            footer,
        } = self;
        let mut open = true;
        let mut shown = Dialog::new(title).opened(Bind::bound(&mut open));
        if let Some(note) = note {
            shown = shown.title_note(note);
        }
        if !buttons.is_empty() {
            shown = shown.buttons(buttons);
        }
        if side {
            shown = shown.button_place(craft_ui::dialog::ButtonPlace::Side);
        }
        if let Some(mut footer) = footer {
            shown = shown.footer(move |ui, _| footer(ui));
        }
        if let Some((size, min)) = size {
            shown = shown
                .resizable(true)
                .overlay(|overlay| overlay.size(size).min_size(min));
        }
        if modeless {
            shown = shown.modeless();
        }
        let output = shown
            .show(ui, |ui, _| {
                // M6.598: craft-ui measures the dialog with a run of the body it does not show, and egui counts the
                // ids of that run too: debug builds marked the dialog's widgets as a second use of their ids on the
                // frame it opened. The measuring run has ids of its own (a measuring run moves no focus and keeps
                // nothing, so its widgets' state is of no use to the run that shows).
                if craft_ui::runtime::measure::active(ui.ctx()) {
                    ui.push_id("disccraft measuring run", |ui| body(ui));
                } else {
                    body(ui);
                }
            })
            .output;
        ui.ctx().data_mut(|data| {
            data.insert_temp(dialog_rect_id(area), output.response.rect);
        });
        match output.picked {
            Some(index) => DialogAnswer::Picked(index),
            None if !open || output.closed.is_some() => DialogAnswer::Closed,
            None => DialogAnswer::Open,
        }
    }
}

impl DialogAnswer {
    /// The answer of an OK / Cancel dialog whose OK was added first: `Some(true)` for OK (or Enter), `Some(false)`
    /// for Cancel, another button, Escape or the close action, `None` while it stays open.
    pub(crate) fn accepted(self) -> Option<bool> {
        match self {
            DialogAnswer::Picked(0) => Some(true),
            DialogAnswer::Picked(_) | DialogAnswer::Closed => Some(false),
            DialogAnswer::Open => None,
        }
    }
}

/// Where the manual's capture script finds the rect of the Craft dialog named `area` ([`dialog`]).
pub(crate) fn dialog_rect_id(area: &str) -> egui::Id {
    egui::Id::unique(area).with("craft_dialog_rect")
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )]

    use super::{CraftTips as _, CraftWidgets as _, Number, button, clamp};

    /// M6.595 with Japanese input: the Enter that confirms a conversion (in the pass of the input method's commit, or
    /// with none) keeps the field and its keyboard; the next Enter commits it and gives the keyboard back.
    #[test]
    fn the_enter_that_confirms_a_conversion_keeps_the_field() {
        for with_enter in [false, true] {
            let ctx = egui::Context::default();
            crate::framework::install_headless(&ctx);
            let mut text = String::from("Name");
            let enter = egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let preedit = |text: &str, range| {
                egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: text.to_owned(),
                    active_range_chars: range,
                })
            };
            let mut commit = vec![
                preedit("", None),
                egui::Event::Ime(egui::ImeEvent::Commit("テスト".to_owned())),
            ];
            if with_enter {
                commit.push(enter.clone());
            }
            let steps = [
                Vec::new(),
                vec![preedit("てすと", Some(0..3))],
                commit,
                Vec::new(),
                vec![enter.clone()],
                Vec::new(),
            ];
            for (pass, events) in steps.into_iter().enumerate() {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(640.0, 480.0),
                    )),
                    events,
                    ..Default::default()
                };
                let mut submitted = false;
                let mut output = ctx.run_ui(input, |ui| {
                    let shown = super::Text::singleline(&mut text)
                        .request_focus(pass == 0)
                        .show(ui);
                    submitted = shown.submitted();
                });
                output.textures_delta.clear();
                let focused = ctx.memory(|memory| memory.focused().is_some());
                assert_eq!(submitted, pass == 4, "with_enter {with_enter}, pass {pass}");
                assert_eq!(focused, pass < 4, "with_enter {with_enter}, pass {pass}");
            }
            assert_eq!(text, "Nameテスト");
        }
    }

    /// M6.595: Enter commits a one-line field and gives the keyboard back, so the window's Ctrl+Z undoes what the
    /// Enter committed (the field kept the keyboard, and its own undo put the old text back into the field).
    #[test]
    fn enter_commits_a_field_and_gives_the_keyboard_back() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut text = String::from("Name");
        let mut committed = false;
        let steps: [Vec<egui::Event>; 4] = [
            Vec::new(),
            vec![egui::Event::Text("d".to_owned())],
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            Vec::new(),
        ];
        for (pass, events) in steps.into_iter().enumerate() {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 480.0),
                )),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let shown = super::Text::singleline(&mut text)
                    .request_focus(pass == 0)
                    .show(ui);
                committed |= shown.committed();
            });
            output.textures_delta.clear();
            if pass == 1 {
                assert!(
                    ctx.memory(|memory| memory.focused().is_some()),
                    "the field took the keyboard"
                );
            }
        }
        assert!(committed, "Enter committed");
        assert_eq!(text, "Named");
        assert_eq!(
            ctx.memory(|memory| memory.focused()),
            None,
            "the field kept the keyboard"
        );
    }

    /// M6.596: a field Tab moved to holds nothing typed, so Ctrl+Z is the window's Undo there; typing in it makes it
    /// the field's own again.
    #[test]
    fn a_field_with_nothing_typed_leaves_undo_to_the_window() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let (mut first, mut second) = (String::from("One"), String::from("Two"));
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let text = |text: &str| egui::Event::Text(text.to_owned());
        let steps = [
            (Vec::new(), true),
            (vec![text("x")], false),
            (vec![key(egui::Key::Tab)], true),
            (Vec::new(), true),
            (vec![text("y")], false),
        ];
        for (pass, (events, clean)) in steps.into_iter().enumerate() {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 480.0),
                )),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let _ = super::Text::singleline(&mut first)
                    .request_focus(pass == 0)
                    .show(ui);
                let _ = super::Text::singleline(&mut second).show(ui);
            });
            output.textures_delta.clear();
            assert_eq!(super::clean_field_has_keys(&ctx), clean, "pass {pass}");
        }
        assert_eq!((first.as_str(), second.as_str()), ("Onex", "Twoy"));
    }

    /// M6.598: a Craft dialog's first frame marks no widget as a second use of its id (craft-ui measures the dialog
    /// with a run of the body it does not show; debug builds painted the warning on every widget of that frame).
    #[test]
    fn a_dialog_opens_with_no_id_clash() {
        fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let (mut on, mut name, mut count) = (true, String::from("Name"), 3_u32);
        let mut painted = Vec::new();
        for _ in 0..3 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let _ = super::dialog("clash test", "Dialog")
                    .button("OK", craft_ui::sections::DialogRole::Accept)
                    .show(ui, |ui| {
                        egui::Grid::new("clash test grid").show(ui, |ui| {
                            ui.label("Name:");
                            let _ = super::Text::singleline(&mut name).show(ui);
                            ui.end_row();
                        });
                        let _ = ui.check(&mut on, "On");
                        let _ = ui.add(Number::new(&mut count).range(1..=10));
                        let _ = ui.add(button("Apply"));
                    });
            });
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .for_each(|clipped| texts(&clipped.shape, &mut painted));
        }
        let clashes: Vec<_> = painted
            .iter()
            .filter(|text| text.contains("use of"))
            .collect();
        assert!(clashes.is_empty(), "{clashes:?}");
    }

    /// M6.597: a tip is the accessible description of the control it is on: a Craft button's and a plain label's.
    #[test]
    fn a_tip_describes_its_control_to_assistive_technology() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        ctx.enable_accesskit();
        let mut ids = Vec::new();
        let mut nodes = Vec::new();
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ids.clear();
                ids.push(ui.add(button("Delete")).tip("Deletes the selected item").id);
                ids.push(ui.label("Size").tip("The size on the disc").id);
            });
            output.textures_delta.clear();
            if let Some(update) = output.platform_output.accesskit_update.take() {
                nodes = update.nodes;
            }
        }
        let description = |id: egui::Id| {
            nodes
                .iter()
                .find(|(node, _)| *node == id.accesskit_id())
                .and_then(|(_, node)| node.description().map(str::to_owned))
        };
        assert_eq!(
            description(ids[0]).as_deref(),
            Some("Deletes the selected item")
        );
        assert_eq!(description(ids[1]).as_deref(), Some("The size on the disc"));
    }

    /// M6.601: a fold opened in a row (a table's cell lays out across) shows its body under the heading. It panicked:
    /// egui indents only a column ("You can only indent vertical layouts").
    #[test]
    fn a_fold_open_in_a_row_shows_its_body() {
        fn texts(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut painted = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.horizontal(|ui| {
                let _ = super::fold(ui, "row fold", "2 errors", (false, Some(true)), |ui| {
                    ui.label("first");
                    ui.label("second");
                });
            });
            egui::Grid::new("fold grid").show(ui, |ui| {
                ui.label("Menu 1");
                let _ = super::fold(ui, "cell fold", "3 errors", (false, Some(true)), |ui| {
                    ui.label("third");
                });
                ui.end_row();
            });
        });
        output.textures_delta.clear();
        output
            .shapes
            .iter()
            .for_each(|clipped| texts(&clipped.shape, &mut painted));
        for text in ["2 errors", "first", "second", "3 errors", "third"] {
            assert!(
                painted.iter().any(|shown| shown == text),
                "{text} in {painted:?}"
            );
        }
    }

    /// M6.594: a tip on a Craft button shows when the pointer rests on it, beside the button's own tooltip memory
    /// (debug builds stopped there: "an id is the base of two open stages in one pass").
    #[test]
    fn a_tip_on_a_craft_control_shows_without_a_clash() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut at = None;
        let mut text = String::from("Name");
        for pass in 0..8 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 480.0),
                )),
                time: Some(f64::from(pass)),
                events: at.map(egui::Event::PointerMoved).into_iter().collect(),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let pressed = ui.add(button("Delete")).tip("Deletes the selected item");
                let field = super::Text::singleline(&mut text).show(ui);
                let field = field.response.tip("Also the volume label");
                // The pointer rests on the button, then on the field.
                at = Some(if pass < 4 {
                    pressed.rect.center()
                } else {
                    field.rect.center()
                });
            });
            output.textures_delta.clear();
        }
    }

    /// The Craft controls show in a window with the UI runtime and change nothing by themselves.
    #[test]
    fn the_controls_show_and_leave_their_values() {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let (mut on, mut count) = (true, 7_u32);
        let mut changed = Vec::new();
        for _ in 0..3 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                changed.push(ui.check(&mut on, "On").changed());
                changed.push(
                    ui.add(Number::new(&mut count).range(1..=10).suffix(" px"))
                        .changed(),
                );
                changed.push(ui.push_button("Go").clicked());
            });
            output.textures_delta.clear();
        }
        assert!(on);
        assert_eq!(count, 7);
        assert!(changed.iter().all(|changed| !changed), "{changed:?}");
    }

    /// M9.90: a Craft dialog stays open by itself, Enter picks its accepting button and Escape closes it, and its rect
    /// is left for the manual's capture script.
    #[test]
    fn a_dialog_answers_enter_and_escape() {
        use super::DialogAnswer;
        use craft_ui::sections::DialogRole;
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let pressed = |key: egui::Key| egui::RawInput {
            events: [true, false]
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .to_vec(),
            ..Default::default()
        };
        let run = |input: egui::RawInput| {
            let mut answer = DialogAnswer::Open;
            let mut output = ctx.run_ui(input, |ui| {
                answer = super::dialog("test_dialog", "Test")
                    .button("OK", DialogRole::Accept)
                    .button("Cancel", DialogRole::Cancel)
                    .show(ui, |ui| {
                        ui.label("Body");
                    });
            });
            output.textures_delta.clear();
            answer
        };
        // A few passes to open; then each key, with a pass after it.
        let mut answers: Vec<DialogAnswer> =
            (0..4).map(|_| run(egui::RawInput::default())).collect();
        assert!(
            answers.iter().all(|answer| *answer == DialogAnswer::Open),
            "{answers:?}"
        );
        let rect =
            ctx.data(|data| data.get_temp::<egui::Rect>(super::dialog_rect_id("test_dialog")));
        assert!(rect.is_some_and(|rect| rect.width() > 0.0), "{rect:?}");
        answers = vec![
            run(pressed(egui::Key::Enter)),
            run(egui::RawInput::default()),
        ];
        assert!(answers.contains(&DialogAnswer::Picked(0)), "{answers:?}");
        assert_eq!(DialogAnswer::Picked(0).accepted(), Some(true));
        answers = (0..3).map(|_| run(egui::RawInput::default())).collect();
        answers.push(run(pressed(egui::Key::Escape)));
        answers.push(run(egui::RawInput::default()));
        assert!(answers.contains(&DialogAnswer::Closed), "{answers:?}");
        assert_eq!(DialogAnswer::Closed.accepted(), Some(false));
        assert_eq!(DialogAnswer::Picked(1).accepted(), Some(false));
        assert_eq!(DialogAnswer::Open.accepted(), None);
    }

    #[test]
    fn a_number_keeps_to_its_range() {
        assert_eq!(clamp(12_u8, &(1..=10)), 10);
        assert_eq!(clamp(0_u8, &(1..=10)), 1);
        assert!((clamp(0.5_f32, &(0.0..=1.0)) - 0.5).abs() < f32::EPSILON);
    }
}
