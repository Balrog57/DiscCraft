//! 画面の見た目（配色、文字の大きさ、余白、パネルの枠、タブ、表の見出し）。
//!
//! 読みやすさの目安にしたのは Encore の画面の明るさの段階（実機で測った値: パネルの地 ≒ #404040、文字 ≒ #D6D6D6、
//! パネルの間に暗い溝、タブは暗い帯の上に置き選択中のタブだけ地と同じ明るさ、表の列見出しは明るい帯）。
//! 色の値と描き方は DiscCraft で決めたもので、Adobe のアイコンや画像などの素材は使わない。
//!
//! 明るさ（M6.480）: 暗い表示（Encore の既定の明るさ）と明るい表示を、環境設定 ▸ 表示方法 で切り替える。画面の色は
//! [`Shade`]（暗い表示の色と明るい表示の色の組）で持ち、描くときに今の表示の色になる。明るい表示の地の段階は Encore の
//! 明るさのスライダーをいちばん明るくした画面で測った値（パネル 242、タブの帯 211、パネルの間の溝 102 など）で、文字は
//! Encore（明るい地に 166 の灰色）より濃くして読みやすくした。

use crate::widgets::CraftTips as _;
use std::sync::atomic::{AtomicBool, Ordering};

use craft_theme::{ColorToken, ColorTokens};
use egui::theme::{DefaultStyle, StyleProvider};
use egui::widget_style::{StyleArgs, TextEditStyle, WidgetState};
use egui::{
    Color32, Context, CornerRadius, FontFamily, FontId, Frame, Margin, Sense, Stroke, TextStyle,
    Theme, Visuals,
};
use serde::{Deserialize, Serialize};

/// The rounding of a small frame: a thumbnail's, a cell's, a clip's.
pub(crate) const FRAME_RADIUS: f32 = 2.0;
/// The room between egui's items (a row's parts, a column's rows).
const ITEM_SPACING: egui::Vec2 = egui::vec2(7.0, 3.0);
/// The room inside egui's buttons around their text.
const BUTTON_PADDING: egui::Vec2 = egui::vec2(7.0, 2.0);
/// The rounding of a window's and a dialog's corners.
const WINDOW_RADIUS: u8 = 4;
/// The rounding of a menu's corners.
const MENU_RADIUS: u8 = 3;
/// The rounding of egui's widgets.
const WIDGET_RADIUS: u8 = 2;
/// The room above and below a panel's content.
const GROUP_MARGIN_Y: i8 = 3;
/// The size of the sorted column's ▲ / ▼.
const SORT_MARK_SIZE: egui::Vec2 = egui::vec2(9.0, 5.0);
/// The box of a group's ▸ / ▼ (Encore's build panel groups).
const GROUP_MARK_BOX: egui::Vec2 = egui::vec2(9.0, 9.0);
/// The ▼ of an open group.
const GROUP_MARK_OPEN: egui::Vec2 = egui::vec2(8.0, 5.0);
/// The ▸ of a folded group.
const GROUP_MARK_SHUT: egui::Vec2 = egui::vec2(5.0, 8.0);
/// The room inside a group's etched frame.
const GROUP_PADDING: Margin = Margin {
    left: 10,
    right: 10,
    top: 6,
    bottom: 6,
};
/// The size an icon of the 16-unit grid is drawn at in a bar.
pub(crate) const BAR_ICON_SIZE: egui::Vec2 = egui::vec2(16.0, 16.0);
/// The size of a square button of a bar (the monitor's safe areas, the subtitle tools).
pub(crate) const BAR_SQUARE: egui::Vec2 = egui::vec2(24.0, 24.0);
/// The height of a control in a bar (a list, a button).
pub(crate) const BAR_CONTROL_HEIGHT: f32 = 22.0;
/// The room above and below a bar button's box inside its row.
pub(crate) const BAR_BOX_INSET: egui::Vec2 = egui::vec2(0.0, 3.0);
/// The least room between two parts that belong together (a value and its arrows).
pub(crate) const HAIR_GAP: f32 = 2.0;
/// The small room between the parts of a compact row or column (a mark and its words, a field and its unit).
pub(crate) const TIGHT_GAP: f32 = 4.0;
/// The room between the rows or parts of a panel or a dialog.
pub(crate) const GAP: f32 = 6.0;
/// The room before a part that stands a little apart (a dialog's note, the next control group).
pub(crate) const WIDE_GAP: f32 = 8.0;
/// The room between groups.
pub(crate) const GROUP_GAP: f32 = 12.0;
/// A 1-point line: an edge, a rule, a mark's outline.
pub(crate) const HAIRLINE: f32 = 1.0;
/// A line a little firmer than a hairline: a ruler's ticks, an active icon's strokes.
pub(crate) const MID_LINE: f32 = 1.5;
/// A 2-point line: a chosen item's outline, a drop target's edge, a handle.
pub(crate) const THICK_LINE: f32 = 2.0;

/// 画面の明るさ（M6.480 から M9.80 までの環境設定 ▸ 表示方法。M9.81 からは [`crate::theme_choice`] の外観）。
/// それより前の `config.toml` を読むためだけに残す。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Appearance {
    /// 暗い表示（Encore の既定）。
    #[default]
    Dark,
    /// 明るい表示。
    Light,
}

/// 明るい表示か（描くときに [`Shade`] がどちらの色になるか）。
static LIGHT: AtomicBool = AtomicBool::new(false);

/// 今の表示が明るい表示か。
pub(crate) fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

/// 画面の明るさを切り替える（egui の部品の配色と、DiscCraft が描く色の両方。次のフレームから）。
pub(crate) fn set_light(ctx: &Context, light: bool) {
    LIGHT.store(light, Ordering::Relaxed);
    ctx.set_theme(if light { Theme::Light } else { Theme::Dark });
    ctx.request_repaint();
}

thread_local! {
    /// M9.81: the colours of the suite theme on screen, by their tokens; `None` while DiscCraft's own palette
    /// (Encore's) shows. Per thread: the UI draws on one, and tests that set a theme do not reach one another.
    static THEMED: std::cell::RefCell<Option<std::rc::Rc<ColorTokens>>> = const { std::cell::RefCell::new(None) };
}

/// The suite theme's colours from now on (`None`: DiscCraft's palette); [`restyle`] gives egui's parts them too.
pub(crate) fn set_themed(colors: Option<ColorTokens>) {
    THEMED.with(|themed| *themed.borrow_mut() = colors.map(std::rc::Rc::new));
}

/// The suite theme's colour of `token`, when a suite theme shows.
fn themed(token: ColorToken) -> Option<Color32> {
    THEMED.with(|themed| {
        themed.borrow().as_ref().map(|colors| {
            let craft_theme::Rgba([r, g, b, a]) = colors.get(token);
            rgba_unmultiplied(r, g, b, a)
        })
    })
}

/// 画面の色: 暗い表示の色と明るい表示の色の組。`Color32` が要るところでは [`Shade::get`] か `into()` で今の表示の
/// 色になる。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shade {
    /// 暗い表示の色。
    pub(crate) dark: Color32,
    /// 明るい表示の色。
    pub(crate) light: Color32,
    /// M9.81: what the colour is for, as a Craft colour token: under a suite theme it takes that token's colour.
    /// `None`: the same colour under every theme (a clip's colour, the video's black).
    pub(crate) token: Option<ColorToken>,
}

impl Shade {
    /// 暗い表示と明るい表示の色。
    pub(crate) const fn new(dark: Color32, light: Color32) -> Self {
        Self {
            dark,
            light,
            token: None,
        }
    }

    /// The same colours, taking `token`'s colour under a suite theme.
    pub(crate) const fn role(self, token: ColorToken) -> Self {
        Self {
            token: Some(token),
            ..self
        }
    }

    /// 灰色の組。
    pub(crate) const fn gray(dark: u8, light: u8) -> Self {
        Self::new(gray(dark), gray(light))
    }

    /// どちらの表示でも同じ色（映像の黒や、選んだ印の色など）。
    pub(crate) const fn same(color: Color32) -> Self {
        Self::new(color, color)
    }

    /// `light` の表示の色。
    pub(crate) const fn pick(self, light: bool) -> Color32 {
        if light { self.light } else { self.dark }
    }

    /// 今の表示の色。
    pub(crate) fn get(self) -> Color32 {
        self.at(is_light())
    }

    /// The colour in the `light` look: the suite theme's for its token when one shows (its look is the one on
    /// screen), else DiscCraft's palette's.
    pub(crate) fn at(self, light: bool) -> Color32 {
        self.token
            .and_then(themed)
            .unwrap_or_else(|| self.pick(light))
    }
}

impl From<Shade> for Color32 {
    fn from(shade: Shade) -> Self {
        shade.get()
    }
}

/// 窓の地（メニューバーの裏。暗い表示は今までどおりほぼ黒）。
pub(crate) const APP_BG: Shade = Shade::gray(8, 236).role(ColorToken::SurfaceChrome);
/// 問題・注意・よい結果の文字（M6.481。色覚の違いでも見分けられる色: 1 型・2 型・3 型色覚のシミュレーション
/// （Machado ほか 2009）で、問題と注意、問題とよい結果の色の差がどれも ΔE 35 以上。暗い表示はばら色・黄・空色、
/// 明るい表示は濃い紅・濃い黄土・青）。色だけに頼らず、[`status_label`] が形の違う印も付ける。
pub(crate) const ERROR_TEXT: Shade =
    Shade::new(rgb(255, 110, 140), rgb(200, 30, 90)).role(ColorToken::StatusBadFg);
pub(crate) const WARNING_TEXT: Shade =
    Shade::new(rgb(240, 228, 66), rgb(140, 110, 0)).role(ColorToken::StatusWarnFg);
pub(crate) const GOOD_TEXT: Shade =
    Shade::new(rgb(120, 190, 255), rgb(0, 90, 200)).role(ColorToken::StatusGoodFg);

/// 行が言っていること（M6.481）: 問題、注意、よい結果。色と、形の違う印で示す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    /// 問題（丸に ×）。
    Error,
    /// 注意（三角に !）。
    Warning,
    /// よい結果（丸に ✓）。
    Good,
}

impl Status {
    /// 今の表示での色。
    pub(crate) fn color(self) -> Color32 {
        match self {
            Status::Error => ERROR_TEXT.get(),
            Status::Warning => WARNING_TEXT.get(),
            Status::Good => GOOD_TEXT.get(),
        }
    }

    /// プロジェクトのチェックの重さ（"error"、"warning"）が言う状態。ほかは `None`（ただの知らせ）。
    pub(crate) fn of_severity(severity: &str) -> Option<Status> {
        let lower = severity.to_lowercase();
        if lower.contains("error") {
            Some(Status::Error)
        } else if lower.contains("warn") {
            Some(Status::Warning)
        } else {
            None
        }
    }
}

/// `status` の印を `rect` に描く（DiscCraft の図形）: 問題は丸に ×、注意は三角に !、よい結果は丸に ✓。中の線は、
/// 印の色が明るければ暗く、暗ければ白く。
pub(crate) fn paint_status_mark(painter: &egui::Painter, rect: egui::Rect, status: Status) {
    let color = status.color();
    let luma = 0.2126 * f32::from(color.r())
        + 0.7152 * f32::from(color.g())
        + 0.0722 * f32::from(color.b());
    let ink = if luma > 140.0 { gray(30) } else { gray(255) };
    let ink_stroke = Stroke::new(MID_LINE, ink);
    let c = rect.center();
    let r = rect.width().min(rect.height()) / 2.0;
    match status {
        Status::Error => {
            painter.circle_filled(c, r, color);
            let d = r * 0.42;
            painter.line_segment([c + egui::vec2(-d, -d), c + egui::vec2(d, d)], ink_stroke);
            painter.line_segment([c + egui::vec2(-d, d), c + egui::vec2(d, -d)], ink_stroke);
        }
        Status::Warning => {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(c.x, c.y - r),
                    egui::pos2(c.x + r, c.y + r * 0.85),
                    egui::pos2(c.x - r, c.y + r * 0.85),
                ],
                color,
                Stroke::NONE,
            ));
            painter.line_segment(
                [
                    egui::pos2(c.x, c.y - r * 0.35),
                    egui::pos2(c.x, c.y + r * 0.25),
                ],
                ink_stroke,
            );
            painter.circle_filled(egui::pos2(c.x, c.y + r * 0.58), 0.9, ink);
        }
        Status::Good => {
            painter.circle_filled(c, r, color);
            painter.add(egui::Shape::line(
                vec![
                    c + egui::vec2(-r * 0.45, 0.0),
                    c + egui::vec2(-r * 0.1, r * 0.38),
                    c + egui::vec2(r * 0.5, -r * 0.38),
                ],
                ink_stroke,
            ));
        }
    }
}

/// `status` の印のあとに、その色の文字（M6.481。色が見分けにくくても印の形で分かる）。
pub(crate) fn status_label(
    ui: &mut egui::Ui,
    status: Status,
    text: impl Into<egui::RichText>,
) -> egui::Response {
    // 長い文字は、ここに置いたふつうのラベルと同じところで折り返す（M6.1089）。印と並べる行は折り返さないので、ダイアログの端で切れていた。
    let wrap = ui.wrap_mode();
    ui.horizontal(|ui| {
        item_gap_x(ui, TIGHT_GAP);
        let side = ui.text_style_height(&TextStyle::Body).clamp(10.0, 16.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), Sense::hover());
        paint_status_mark(ui.painter(), rect, status);
        let text: egui::RichText = text.into();
        ui.add(egui::Label::new(text.color(status.color())).wrap_mode(wrap))
    })
    .inner
}
/// パネルの間の溝（Encore の明るい表示: 102）。
pub(crate) const GUTTER: Shade = Shade::gray(16, 102).role(ColorToken::SurfaceCanvas);
/// パネルの地（Encore: 64 / 242）。
pub(crate) const PANEL: Shade = Shade::gray(60, 242).role(ColorToken::SurfacePanel);
/// タブの帯（Encore: 49 / 211）。
pub(crate) const TAB_STRIP: Shade = Shade::gray(43, 211).role(ColorToken::SurfaceBackground);
/// 表の列見出しの帯（一覧の見出しのグラデーションの描けない表で）。
pub(crate) const HEADER: Shade = Shade::gray(76, 226).role(ColorToken::SurfaceRaised);
/// 一覧の見出し（Encore のプロジェクトパネル、M6.468）：上から下へ 98 から 64、上の線 35、下の線 20。
const HEADER_TOP: Shade = Shade::gray(98, 250).role(ColorToken::SurfaceRaised);
const HEADER_BOTTOM: Shade = Shade::gray(64, 226).role(ColorToken::SurfaceRaised);
const HEADER_LINE_TOP: Shade = Shade::gray(35, 190).role(ColorToken::LineDivider);
const HEADER_LINE_BOTTOM: Shade = Shade::gray(20, 160).role(ColorToken::LineBorder);
/// 見出しの列の境目の溝（Encore: 明 87・暗 33・明 87）。
const GROOVE_LIGHT: Shade = Shade::gray(87, 251).role(ColorToken::LineDivider);
const GROOVE_DARK: Shade = Shade::gray(33, 170).role(ColorToken::LineBorder);
/// 表の行の下の区切り線（Encore: 64 の地に 59。1 行おきの縞はない）。
const ROW_LINE: Shade = Shade::gray(59, 222).role(ColorToken::LineDivider);
/// ライブラリの一覧の箱の線（Encore: パネルの地に 6 の線。M6.485）。
pub(crate) const LIST_EDGE: Shade = Shade::gray(6, 150).role(ColorToken::LineFrame);
/// ライブラリの一覧の行の間の線（Encore: 64 の地に 54）。
pub(crate) const LIST_ROW_LINE: Shade = Shade::gray(50, 222).role(ColorToken::LineDivider);
/// 並べ替えの印（▲ / ▼）。
const SORT_MARK: Shade = Shade::gray(200, 70).role(ColorToken::TextMuted);
/// 表の行の間（Encore: 行は 19 おき。18 のセルと 1 の間）。
const ROW_GAP: f32 = 1.0;
/// 入力欄やキャンバスの外側。
const FIELD: Shade = Shade::gray(38, 255).role(ColorToken::SurfaceSunken);
/// ダイアログとポップアップの地。
const WINDOW: Shade = Shade::gray(66, 236).role(ColorToken::SurfaceRaised);
/// 枠線。
pub(crate) const BORDER: Shade = Shade::gray(28, 165).role(ColorToken::LineBorder);
/// 操作中のパネルを囲む線（Encore で測った色。M6.474）。
pub(crate) const FOCUS_OUTLINE: Shade = Shade::same(rgb(210, 154, 0)).role(ColorToken::LineFocus);
/// マウスが乗った道具やモニターの操作バーのボタンのアイコン（Encore で測った金色。M6.476。明るい地では濃く）。
pub(crate) const HOVER_ICON: Shade =
    Shade::new(rgb(188, 145, 36), rgb(156, 104, 0)).role(ColorToken::AccentText);
/// モニターの操作バーのアイコン（Encore: 187）。
pub(crate) const BAR_ICON: Shade = Shade::gray(187, 70).role(ColorToken::TextMuted);
/// マウスが乗ったボタンの箱（Encore: 縁 19、内側の上の明るい線 111、地は上 90 から下 67）。
const HOVER_EDGE: Shade = Shade::gray(19, 130).role(ColorToken::LineControlEdge);
const HOVER_SHINE: Shade = Shade::gray(111, 255).role(ColorToken::LineDivider);
const HOVER_TOP: Shade = Shade::gray(90, 252).role(ColorToken::StateHover);
const HOVER_BOTTOM: Shade = Shade::gray(67, 222).role(ColorToken::StateHover);
/// 選んでいる道具の、くぼんだ箱（Encore: 地 46、縁 6、下に明るい線 78）。
const SUNKEN: Shade = Shade::gray(46, 205).role(ColorToken::SurfaceSunken);
const SUNKEN_EDGE: Shade = Shade::gray(6, 120).role(ColorToken::LineFrame);
/// 文字。
pub(crate) const TEXT: Shade = Shade::gray(216, 34).role(ColorToken::TextNormal);
/// 見出しや選択中のタブの文字。
pub(crate) const TEXT_STRONG: Shade = Shade::gray(242, 0).role(ColorToken::TextNormal);
/// 選ばれていないタブなど、控えめな文字。
pub(crate) const TEXT_WEAK: Shade = Shade::gray(156, 105).role(ColorToken::TextMuted);
/// Where a drop lands (files over the window, a clip over a track), and a part picked on the menu's canvas: the
/// theme's accent (M9.88).
pub(crate) const DROP_ACCENT: Shade =
    Shade::same(rgb(0x4a, 0x90, 0xff)).role(ColorToken::AccentSolid);
/// The menu canvas's guides and handles (a text box's edges, a graphic's handles): the theme's accent text (M9.88).
pub(crate) const GUIDE_ACCENT: Shade = Shade::same(rgb(120, 200, 255)).role(ColorToken::AccentText);
/// 選択の地。
const SELECTION: Shade =
    Shade::new(rgb(50, 96, 148), rgb(164, 200, 240)).role(ColorToken::StateTextSelection);
/// 表の選択中の行の地（Encore: 青ではなく 79 の灰色。M6.468。明るい表示は 217）。
pub(crate) const SELECTION_ROW: Shade = Shade::gray(79, 214).role(ColorToken::StateSelected);

/// タブの帯の高さ。
pub(crate) const TAB_HEIGHT: f32 = 24.0;
/// パネルの内側の余白（左右と下。上はタブの帯がパネルの縁に付くように 0）。
pub(crate) const GROUP_MARGIN: i8 = 6;
/// 隣のパネルとの間の溝の半分の幅。
const GUTTER_HALF: i8 = 1;

/// 配色と文字の大きさを設定する（暗い表示と明るい表示の両方）。初めは環境設定に保存した外観の暗い / 明るい表示
/// （システムに合わせるときは、最初のフレームで [`crate::theme_choice`] が決め直す）。
pub fn apply_theme(ctx: &Context) {
    set_light(
        ctx,
        crate::workspace::load_theme_choice().mode == crate::theme_choice::ModeSetting::Light,
    );
    restyle(ctx);
    ctx.replace_widget_theme::<TextEditStyle>(EncoreFields);
}

/// egui's colours and text sizes again, from the colours of now (M9.81: after the theme changed).
pub(crate) fn restyle(ctx: &Context) {
    for theme in [Theme::Dark, Theme::Light] {
        apply_style(ctx, theme);
    }
}

/// `theme` の表示の配色と文字の大きさ。
fn apply_style(ctx: &Context, theme: Theme) {
    ctx.style_mut_of(theme, |style| {
        style.visuals = visuals(theme == Theme::Light);
        // The other Craft apps' size (M9.68: 12 px; Encore's Tahoma at 11 px until then).
        let body = crate::fonts::body_size();
        style.text_styles = [
            (
                TextStyle::Small,
                FontId::new(body - 1.5, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(body, FontFamily::Proportional)),
            (
                TextStyle::Button,
                FontId::new(body, FontFamily::Proportional),
            ),
            (
                TextStyle::Heading,
                FontId::new(body + 3.0, FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(body, FontFamily::Monospace),
            ),
        ]
        .into();
        style.spacing.item_spacing = ITEM_SPACING;
        style.spacing.button_padding = BUTTON_PADDING;
        style.spacing.interact_size.y = 18.0;
    });
}

/// A dialog's default answer (OK, Yes, Create, Close…): the Craft apps' primary button (M6.510, M9.84 craft-ui's).
pub(crate) fn default_button(text: impl Into<String>) -> crate::widgets::CraftButton {
    crate::widgets::button(text).primary()
}

/// A dialog's other buttons (Cancel, No, Browse…): the Craft apps' outline button (M6.510, M6.511, M9.84).
pub(crate) fn dialog_button(text: impl Into<String>) -> crate::widgets::CraftButton {
    crate::widgets::button(text).secondary()
}

/// Encore's text fields (M6.465, measured on its Properties and Build panels): light grey (159) in a dark edge (6),
/// with black text. A read-only one stays as egui draws it (no ground, the panel's text colour).
struct EncoreFields;

/// A text field's ground, edge, text and hint (Encore: 159, 6 and black; white in a grey edge in the light look).
const FIELD_LIGHT: Shade = Shade::gray(159, 255).role(ColorToken::SurfaceControl);
const FIELD_EDGE: Shade = Shade::gray(6, 150).role(ColorToken::LineControlEdge);
const FIELD_TEXT: Color32 = gray(0);
const FIELD_HINT: Shade = Shade::gray(96, 140).role(ColorToken::TextFaint);

// The look of the egui text fields left (the hot text, the subtitle box, the menu text's field).
#[allow(clippy::disallowed_types)]
impl StyleProvider<TextEditStyle> for EncoreFields {
    fn style(&mut self, args: &StyleArgs<'_>) -> TextEditStyle {
        use egui::class::HasClasses as _;
        let mut style = StyleProvider::<TextEditStyle>::style(&mut DefaultStyle, args);
        if args.classes.has_class(&egui::TextEdit::CLASS_READ_ONLY) {
            return style;
        }
        style.atom_layout.frame.fill = FIELD_LIGHT.get();
        // While typing, the edge stays egui's (the selection colour) so the focus shows.
        if args.state != WidgetState::Active {
            style.atom_layout.frame.stroke = Stroke::new(HAIRLINE, FIELD_EDGE);
        }
        style.atom_layout.text_style.color = FIELD_TEXT;
        style.hint_text_color = FIELD_HINT.get();
        style.prefix_suffix_color = FIELD_TEXT;
        style
    }
}

/// egui's colours for the dark look (`light` false) or the light one.
fn visuals(light: bool) -> Visuals {
    let c = |shade: Shade| shade.at(light);
    let mut visuals = if light {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    visuals.panel_fill = c(PANEL);
    visuals.window_fill = c(WINDOW);
    visuals.window_stroke = Stroke::new(HAIRLINE, c(BORDER));
    visuals.extreme_bg_color = c(FIELD);
    visuals.faint_bg_color = c(Shade::gray(65, 236).role(ColorToken::StateStripe));
    visuals.code_bg_color = c(FIELD);
    visuals.override_text_color = None;
    visuals.selection.bg_fill = c(SELECTION);
    visuals.selection.stroke = Stroke::new(HAIRLINE, c(TEXT_STRONG));
    // The text cursor stands in Encore's light fields (M6.465).
    visuals.text_cursor.stroke.color = FIELD_TEXT;
    visuals.window_corner_radius = CornerRadius::same(WINDOW_RADIUS);
    visuals.menu_corner_radius = CornerRadius::same(MENU_RADIUS);

    let radius = CornerRadius::same(WIDGET_RADIUS);
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = c(PANEL);
    widgets.noninteractive.weak_bg_fill = c(PANEL);
    widgets.noninteractive.bg_stroke = Stroke::new(HAIRLINE, c(BORDER));
    widgets.noninteractive.fg_stroke = Stroke::new(HAIRLINE, c(TEXT));
    widgets.noninteractive.corner_radius = radius;
    for (state, fill, text) in [
        (
            &mut widgets.inactive,
            Shade::gray(76, 226).role(ColorToken::SurfaceControl),
            TEXT,
        ),
        (
            &mut widgets.hovered,
            Shade::gray(90, 236).role(ColorToken::StateHover),
            TEXT_STRONG,
        ),
        (
            &mut widgets.active,
            Shade::gray(104, 212).role(ColorToken::StatePressed),
            TEXT_STRONG,
        ),
        (
            &mut widgets.open,
            Shade::gray(84, 230).role(ColorToken::StateSelected),
            TEXT_STRONG,
        ),
    ] {
        state.bg_fill = c(fill);
        state.weak_bg_fill = c(fill);
        state.bg_stroke = Stroke::new(HAIRLINE, c(BORDER));
        state.fg_stroke = Stroke::new(HAIRLINE, c(text));
        state.corner_radius = radius;
    }
    visuals
}

/// ツールバーとステータスバーの枠。
pub(crate) fn bar_frame() -> Frame {
    Frame::new()
        .fill(PANEL.get())
        .inner_margin(Margin::symmetric(GROUP_MARGIN, GROUP_MARGIN_Y))
        .outer_margin(Margin::same(GUTTER_HALF))
}

/// 列見出しのある表。1 行目（見出し）に明るい帯、行は 19 おき（Encore、M6.468: 1 行おきの縞はない）。
pub(crate) fn table(id_salt: &str) -> egui::Grid {
    table_selecting_rows(id_salt, Vec::new())
}

/// 一覧（[`TableFill`] と組にする表）: 選択中の行（見出しを除いた 0 始まり）を行全体の選択の色で塗る。見出しは
/// [`TableFill`] が Encore のグラデーションで、行の区切り線は [`table_row`] が描く（M6.468）。
pub(crate) fn table_selecting(id_salt: &str, selected: Option<usize>) -> egui::Grid {
    egui::Grid::new(id_salt)
        .min_col_width(48.0)
        .spacing([7.0, ROW_GAP])
        .with_row_color(move |row, _style| match row.checked_sub(1) {
            Some(body) if Some(body) == selected => Some(SELECTION_ROW.get()),
            _ => None,
        })
}

/// [`table`] で、選んでいる行が複数あるもの（見出しを除いた 0 始まり。M6.425: チャプター再生リストの左の表）。
pub(crate) fn table_selecting_rows(
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    selected: Vec<usize>,
) -> egui::Grid {
    egui::Grid::new(id_salt)
        .min_col_width(48.0)
        .spacing([7.0, ROW_GAP])
        .with_row_color(move |row, _style| match row.checked_sub(1) {
            None => Some(HEADER.get()),
            Some(body) if selected.contains(&body) => Some(SELECTION_ROW.get()),
            Some(_) => None,
        })
}

/// The box round a tool or a monitor bar's button under the pointer (M6.476, the look measured on Encore's toolbar
/// and monitor bar): a dark edge, a light line inside along its top, a ground shaded a little lighter than the bar.
/// The icon on it is drawn in [`HOVER_ICON`].
pub(crate) fn hover_box(painter: &egui::Painter, rect: egui::Rect) {
    use egui::emath::GuiRounding as _;
    let rect = rect.round_to_pixels(painter.pixels_per_point());
    let inner = rect.shrink(1.0);
    painter.add(shaded(inner, HOVER_TOP.get(), HOVER_BOTTOM.get()));
    painter.hline(
        inner.x_range(),
        inner.min.y + 0.5,
        Stroke::new(HAIRLINE, HOVER_SHINE),
    );
    painter.rect_stroke(
        rect,
        0.0,
        Stroke::new(HAIRLINE, HOVER_EDGE),
        egui::StrokeKind::Inside,
    );
}

/// The chosen tool's box (M6.476, Encore's toolbar): sunk into the bar, a dark ground in a near-black edge with a
/// light line under it.
pub(crate) fn sunken_box(painter: &egui::Painter, rect: egui::Rect) {
    use egui::emath::GuiRounding as _;
    let rect = rect.round_to_pixels(painter.pixels_per_point());
    painter.rect_filled(rect, 0.0, SUNKEN);
    painter.rect_stroke(
        rect,
        0.0,
        Stroke::new(HAIRLINE, SUNKEN_EDGE),
        egui::StrokeKind::Inside,
    );
    painter.hline(
        rect.x_range(),
        rect.max.y + 0.5,
        Stroke::new(HAIRLINE, GROUP_LIGHT),
    );
}

/// The line between a bar's groups of buttons (Encore's monitor bar: a dark line with a light one beside it).
pub(crate) fn bar_separator(painter: &egui::Painter, x: f32, y: egui::Rangef) {
    let x = x.round();
    painter.vline(x + 0.5, y, Stroke::new(HAIRLINE, GROUP_DARK));
    painter.vline(x + 1.5, y, Stroke::new(HAIRLINE, GROUP_LIGHT));
}

/// A rectangle shaded from `top` down to `bottom`.
fn shaded(rect: egui::Rect, top: Color32, bottom: Color32) -> egui::Shape {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    egui::Shape::mesh(mesh)
}

/// The header row of a list `table` wide, its cells `height` high (Encore: shaded 98 to 64 with a dark line above and
/// below).
fn header_shapes(table: egui::Rect, height: f32) -> Vec<egui::Shape> {
    let body = egui::Rect::from_min_max(
        egui::pos2(table.min.x, table.min.y - 1.0),
        egui::pos2(table.max.x, table.min.y + height),
    );
    vec![
        shaded(body, HEADER_TOP.get(), HEADER_BOTTOM.get()),
        egui::Shape::hline(
            body.x_range(),
            body.min.y + 0.5,
            Stroke::new(HAIRLINE, HEADER_LINE_TOP),
        ),
        egui::Shape::hline(
            body.x_range(),
            body.max.y + 0.5,
            Stroke::new(HAIRLINE, HEADER_LINE_BOTTOM),
        ),
    ]
}

/// 表の並べ替え。Encore と同じく、見出しを押すとその列で並び、同じ列をもう一度押すと向きが変わる。向きは
/// 列を変えても保つ（名前 ▼ のまま 種類 を押すと 種類 ▼）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TableSort {
    /// 並べ替えている列（0 始まり）。
    pub(crate) column: usize,
    /// 昇順か。
    pub(crate) ascending: bool,
}

impl Default for TableSort {
    fn default() -> Self {
        Self {
            column: 0,
            ascending: true,
        }
    }
}

/// 並べ替えの鍵。文字は大文字小文字を区別せず、値のない欄は昇順で最後になる。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SortKey {
    Text(String),
    Number(f64),
    None,
}

impl SortKey {
    fn rank(&self) -> u8 {
        match self {
            SortKey::Number(_) => 0,
            SortKey::Text(_) => 1,
            SortKey::None => 2,
        }
    }

    fn compare(&self, other: &SortKey) -> std::cmp::Ordering {
        match (self, other) {
            (SortKey::Number(a), SortKey::Number(b)) => a.total_cmp(b),
            (SortKey::Text(a), SortKey::Text(b)) => a
                .to_lowercase()
                .cmp(&b.to_lowercase())
                .then_with(|| a.cmp(b)),
            _ => self.rank().cmp(&other.rank()),
        }
    }
}

/// 表の見出しのセル。押すと並べ替えが変わる（並べ替えている列の ▲ / ▼ は [`resizable_header`] が列の右端に描く）。
pub(crate) fn sort_header(
    ui: &mut egui::Ui,
    sort: &mut TableSort,
    column: usize,
    label: &str,
) -> egui::Response {
    let response = ui
        .add(egui::Label::new(label).sense(Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        if sort.column == column {
            sort.ascending = !sort.ascending;
        } else {
            sort.column = column;
        }
    }
    response
}

/// 表の列の幅（見出しの右端をドラッグして決めたもの）。キーは「表:列」。ない列は中身に合わせる。
pub(crate) type ColumnWidths = std::collections::BTreeMap<String, f32>;
/// ドラッグで決められるいちばん狭い列の幅。
const COLUMN_MIN: f32 = 32.0;
/// いちばん広い列の幅。
const COLUMN_MAX: f32 = 2000.0;

/// 見出しの右端のつまみの操作。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ColumnEdge {
    /// ドラッグした: 列の幅をこの値に。
    Width(f32),
    /// ダブルクリックした: 決めた幅を消して初めの幅（中身に合わせる幅か、プロジェクトの表なら Encore の幅）に戻す。
    Fit,
}

/// 幅を変えられる列の見出し（Encore の表と同じく、見出しの右端の境目をドラッグすると列の幅が変わり、
/// ダブルクリックで中身に合わせた幅に戻る）。押すと [`sort_header`] と同じく並べ替える。`width` は決めた幅
/// （`None` は中身に合わせる）。見出しの応答と、このフレームでのつまみの操作を返す。
pub(crate) fn resizable_header(
    ui: &mut egui::Ui,
    sort: &mut TableSort,
    column: usize,
    label: &str,
    width: Option<f32>,
) -> (egui::Response, Option<ColumnEdge>) {
    let left = ui.cursor().min.x;
    // 中身に合わせる列は、前のフレームで表が決めた列の幅（グリッドのセルの幅）から始める。
    let current = width.unwrap_or_else(|| ui.available_width());
    let (response, cell) = fixed_cell(ui, width, |ui| sort_header(ui, sort, column, label));
    let gap = ui.spacing().item_spacing.x;
    let right = left + current.max(cell.width());
    let edge_x = right + gap / 2.0;
    let handle = egui::Rect::from_min_max(
        egui::pos2(edge_x - 4.0, cell.top()),
        egui::pos2(edge_x + 4.0, cell.bottom()),
    );
    let edge = ui.interact(
        handle,
        ui.make_persistent_id(("column_edge", column)),
        Sense::click_and_drag(),
    );
    // Encore: a groove between columns (light, dark, light); it lights up under the pointer.
    let middle = if edge.hovered() || edge.dragged() {
        TEXT
    } else {
        GROOVE_DARK
    };
    let edge_x = edge_x.round();
    for (x, color) in [
        (edge_x - 1.0, GROOVE_LIGHT),
        (edge_x, middle),
        (edge_x + 1.0, GROOVE_LIGHT),
    ] {
        ui.painter()
            .vline(x + 0.5, cell.y_range(), Stroke::new(HAIRLINE, color));
    }
    // The sorted column's mark at its right end (Encore: 名前 ▲).
    if sort.column == column {
        let center = egui::pos2(right - 6.0, cell.center().y);
        let (dir, size) = (if sort.ascending { -1.0 } else { 1.0 }, SORT_MARK_SIZE);
        let _ = ui.painter().add(crate::scroll_bars::arrow(
            center,
            egui::vec2(0.0, dir),
            size,
            SORT_MARK.get(),
        ));
    }
    if edge.hovered() || edge.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let action = if edge.double_clicked() {
        Some(ColumnEdge::Fit)
    } else if edge.dragged() && edge.drag_delta().x != 0.0 {
        Some(ColumnEdge::Width(
            (current + edge.drag_delta().x).clamp(COLUMN_MIN, COLUMN_MAX),
        ))
    } else {
        None
    };
    (response, action)
}

/// 1 つの表の、幅を変えられる列（1 フレームぶん）: 決めた幅と、表を描いたあとで当てる見出しの右端の操作。
pub(crate) struct Columns {
    widths: Vec<Option<f32>>,
    /// このフレームの見出しの右端の操作（列の番号と操作）。
    pub(crate) edges: Vec<(usize, ColumnEdge)>,
}

impl Columns {
    /// 列ごとの決めた幅（`None` は中身に合わせる）。
    pub(crate) fn new(widths: Vec<Option<f32>>) -> Self {
        Self {
            widths,
            edges: Vec::new(),
        }
    }

    fn width(&self, column: usize) -> Option<f32> {
        self.widths.get(column).copied().flatten()
    }

    /// 列 `column` の見出し（[`resizable_header`]）。
    pub(crate) fn header(
        &mut self,
        ui: &mut egui::Ui,
        sort: &mut TableSort,
        column: usize,
        label: &str,
    ) -> egui::Response {
        let (response, edge) = resizable_header(ui, sort, column, label, self.width(column));
        if let Some(edge) = edge {
            self.edges.push((column, edge));
        }
        response
    }

    /// 列 `column` のセルに文字を置き、セルの範囲を返す。
    pub(crate) fn label(
        &self,
        ui: &mut egui::Ui,
        column: usize,
        text: impl Into<egui::WidgetText>,
    ) -> egui::Rect {
        fixed_cell(ui, self.width(column), |ui| ui.label(text)).1
    }

    /// 列 `column` のセルに `add` で描き、その結果とセルの範囲を返す。
    pub(crate) fn cell<R>(
        &self,
        ui: &mut egui::Ui,
        column: usize,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> (R, egui::Rect) {
        fixed_cell(ui, self.width(column), add)
    }
}

/// 表のセル。`width` があればその幅ちょうどにし、入りきらない文字は「…」で切る。`None` は中身の大きさ。
/// `add` の結果と、セルの範囲を返す。
pub(crate) fn fixed_cell<R>(
    ui: &mut egui::Ui,
    width: Option<f32>,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, egui::Rect) {
    match width {
        None => {
            let response = ui.scope(add);
            (response.inner, response.response.rect)
        }
        Some(width) => {
            let height = ui.spacing().interact_size.y;
            let response = ui.allocate_ui_with_layout(
                egui::vec2(width, height),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_width(width);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    add(ui)
                },
            );
            (response.inner, response.response.rect)
        }
    }
}

/// How many of a cell's first characters Encore keeps when it shortens the text (M6.469: "SUMMER ...2014 20th
/// Anniversary", "トランスコード...ません").
const ELIDE_HEAD: usize = 7;
/// The room Encore keeps clear at the right end of a cell whose text it shortens.
const ELIDE_MARGIN: f32 = 3.0;

/// How Encore shortens a cell's text that does not fit in `room`, given each character's width and the width of
/// "...": its first [`ELIDE_HEAD`] characters, "..." and as many of its last characters as fit; when those leave no
/// room for any of the end, "..." and the end alone ("...いません"). `None` when the text fits whole; `(head, tail)`
/// character counts otherwise ((0, 0): only "...").
///
/// M6.1001: a character without a width of its own (an accent, a Thai or Hebrew vowel sign, the second letter of an
/// Arabic ligature) belongs to the one before it: the text is not cut between them.
pub(crate) fn elide_parts(widths: &[f32], dots: f32, room: f32) -> Option<(usize, usize)> {
    if room.is_nan() {
        return Some((0, 0));
    }
    let total: f32 = widths.iter().sum();
    if total <= room {
        return None;
    }
    let count = widths.len();
    // Past the characters that belong to the last one of a head of `head`.
    let whole = |head: usize| {
        let joined = widths.iter().skip(head).take_while(|width| **width <= 0.0);
        if head == 0 { 0 } else { head + joined.count() }
    };
    for head in [whole(ELIDE_HEAD.min(count)), 0] {
        let head_width: f32 = widths.iter().take(head).sum();
        let left = room - head_width - dots;
        if left < 0.0 {
            continue;
        }
        let mut tail = 0;
        let mut tail_width = 0.0;
        for width in widths.iter().skip(head).rev() {
            if tail_width + width > left {
                break;
            }
            tail_width += width;
            tail += 1;
        }
        // What belongs to the character cut off before the end goes with it.
        tail -= widths
            .iter()
            .skip(count - tail)
            .take_while(|width| **width <= 0.0)
            .count();
        if head == 0 || tail > 0 {
            return Some((head, tail));
        }
    }
    Some((0, 0))
}

/// What a button takes beside its text: its padding, its edge and the gap before it.
const BUTTON_FRAME: f32 = 40.0;

/// A label in the room left in its cell, shortened as Encore shortens a list's text when it does not fit (see
/// [`elide_parts`]); the whole text shows under the pointer then.
pub(crate) fn elided_label(ui: &mut egui::Ui, text: &str) -> egui::Response {
    // Encore keeps a few pixels clear at a cell's right end.
    let room = ui.available_width() - ELIDE_MARGIN;
    match elided(ui, text, room) {
        Some(shown) => ui.label(shown).tip(text),
        None => ui.label(text),
    }
}

/// [`elided_label`] in at most `room` points: a name in a table (a grid's cell takes all it asks for), so that a long
/// one does not push the columns after it out of sight (M6.1004).
pub(crate) fn label_within(ui: &mut egui::Ui, text: &str, room: f32) -> egui::Response {
    let size = egui::vec2(room, ui.spacing().interact_size.y);
    ui.allocate_ui(size, |ui| elided_label(ui, text)).inner
}

/// What a button saying `text` takes in a row, with the gap before it. A field beside it leaves this much: a button with
/// less room shows only the start of its text (M6.1004: "Brow…").
pub(crate) fn button_room(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, TEXT.get());
    galley.size().x + BUTTON_FRAME
}

/// `text` shortened to `room` points as [`elide_parts`] does; `None` when it fits whole.
pub(crate) fn elided(ui: &egui::Ui, text: &str, room: f32) -> Option<String> {
    elided_in(ui, text, &egui::TextStyle::Body.resolve(ui.style()), room)
}

/// [`elided`] for a text painted in `font`.
pub(crate) fn elided_in(
    ui: &egui::Ui,
    text: &str,
    font: &egui::FontId,
    room: f32,
) -> Option<String> {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), TEXT.get());
    if galley.size().x <= room {
        return None;
    }
    let glyphs: Vec<(char, f32)> = galley
        .rows
        .iter()
        .flat_map(|row| {
            row.glyphs
                .iter()
                .map(|glyph| (glyph.chr, glyph.advance_width))
        })
        .collect();
    let dots = ui
        .painter()
        .layout_no_wrap("...".to_owned(), font.clone(), TEXT.get())
        .size()
        .x;
    let widths: Vec<f32> = glyphs.iter().map(|(_, width)| *width).collect();
    let (head, tail) = elide_parts(&widths, dots, room)?;
    let mut shown: String = glyphs.iter().take(head).map(|(c, _)| *c).collect();
    shown.push_str("...");
    let skip = glyphs.len().saturating_sub(tail);
    shown.extend(glyphs.iter().skip(skip).map(|(c, _)| *c));
    Some(shown)
}

/// `rows` を `sort` の列と向きで並べ替える（同じ鍵の行は元の順のまま）。
pub(crate) fn sort_rows<T>(rows: &mut [T], sort: TableSort, key: impl Fn(&T, usize) -> SortKey) {
    rows.sort_by(|a, b| {
        let order = key(a, sort.column).compare(&key(b, sort.column));
        if sort.ascending {
            order
        } else {
            order.reverse()
        }
    });
}

/// 表を Encore と同じく横幅いっぱいに見せる: 見出しの行の最後に空きのセルを置き、見出しの帯と行の帯を
/// パネルの右端まで伸ばす。空きの幅は前のフレームの表の幅から求める。
pub(crate) struct TableFill {
    key: egui::Id,
    /// 空きのセルの幅。
    filler: f32,
    /// 列（空きのセルを除く）と、その後ろの間隔を合わせた幅。
    columns: f32,
    /// 見出しの帯を表の後ろに描く場所（表を描く前に取り、描いたあとで大きさが分かってから埋める）。
    header: egui::layers::ShapeIdx,
}

impl TableFill {
    pub(crate) fn new(ui: &egui::Ui, id_salt: &str) -> Self {
        let key = egui::Id::unique("table_fill").with(id_salt);
        let (total, filler) = ui
            .data(|data| data.get_temp::<(f32, f32)>(key))
            .unwrap_or((0.0, 0.0));
        let columns = (total - filler).max(0.0);
        let filler = (ui.available_width() - columns).max(0.0);
        let header = ui.painter().add(egui::Shape::Noop);
        Self {
            key,
            filler,
            columns,
            header,
        }
    }

    /// 見出しの行の最後（`end_row` の前）に置く空きのセル。
    pub(crate) fn cell(&self, ui: &mut egui::Ui) {
        let _ = ui.allocate_space(egui::vec2(self.filler, 0.0));
    }

    /// 行の右端をパネルの右端までにした、行の最後のセル（[`table_row`] に渡す）。
    pub(crate) fn row_end(&self, first: egui::Rect, last: egui::Rect) -> egui::Rect {
        let right = first.min.x + self.columns + self.filler;
        egui::Rect::from_min_max(last.min, egui::pos2(last.max.x.max(right), last.max.y))
    }

    /// 表を描いたあとで、見出しの帯を表の後ろに描き、表の幅を覚える（変わったら描き直す）。
    pub(crate) fn store(&self, ui: &egui::Ui, table: egui::Rect) {
        let gap = ui.spacing().item_spacing.x / 2.0;
        let wide = egui::Rect::from_min_max(egui::pos2(table.min.x - gap, table.min.y), table.max);
        ui.painter().set(
            self.header,
            egui::Shape::Vec(header_shapes(wide, ui.spacing().interact_size.y)),
        );
        let stored = (table.width(), self.filler);
        let before = ui.data(|data| data.get_temp::<(f32, f32)>(self.key));
        if before.is_none_or(|(width, filler)| {
            (width - stored.0).abs() > 0.5 || (filler - stored.1).abs() > 0.5
        }) {
            ui.data_mut(|data| data.insert_temp(self.key, stored));
            ui.ctx().request_repaint();
        }
    }
}

/// ダイアログの本体: ウィンドウの高さから `reserved`（見出しとボタンの行の分）を引いた高さまで。それより高い中身は
/// スクロールする（低い解像度や大きな表示倍率の画面でも、ボタンが画面の外に出ない。M9.37）。
pub(crate) fn dialog_body(
    ui: &mut egui::Ui,
    id: &str,
    reserved: f32,
    add: impl FnOnce(&mut egui::Ui),
) {
    let room = (ui.ctx().content_rect().height() - reserved).max(160.0);
    let _ = egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(room)
        .show(ui, add);
}

/// 枠で囲んだグループ（Encore のビルドパネルの「ソース」「保存先」などと同じ）。見出しを押すと中身をたたむ。
/// Encore と同じく、見出し（▼ ソース）は枠の上、枠は中身を彫り込みの線で囲み（暗い線と、1 ずらした明るい線。
/// 塗りはない。M6.471）、横幅いっぱいに広げ、グループの間を少し空ける。
pub(crate) fn group_box(
    ui: &mut egui::Ui,
    id_salt: &str,
    title: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    let id = ui.make_persistent_id(("group_box", id_salt));
    let mut open = ui.data_mut(|data| *data.get_persisted_mut_or(id, true));
    // The heading: a triangle (down while open) and the title, in from the frame's edge (Encore: ▼ 24 in).
    ui.horizontal(|ui| {
        ui.add_space(GROUP_INSET + 6.0);
        let (mark, _) = ui.allocate_exact_size(GROUP_MARK_BOX, Sense::hover());
        let direction = if open {
            egui::vec2(0.0, 1.0)
        } else {
            egui::vec2(1.0, 0.0)
        };
        let size = if open {
            GROUP_MARK_OPEN
        } else {
            GROUP_MARK_SHUT
        };
        let _ = ui.painter().add(crate::scroll_bars::arrow(
            mark.center(),
            direction,
            size,
            ui.visuals().text_color(),
        ));
        let title = ui.add(egui::Label::new(title).sense(Sense::click()));
        let mark = ui.interact(mark, id.with("mark"), Sense::click());
        if title.clicked() || mark.clicked() {
            open = !open;
            ui.data_mut(|data| data.insert_persisted(id, open));
        }
    });
    if open {
        let inner = Frame::new()
            .outer_margin(Margin {
                left: GROUP_INSET as i8,
                right: GROUP_INSET as i8,
                top: 0,
                bottom: 0,
            })
            .inner_margin(GROUP_PADDING)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                body(ui);
            });
        let rect = inner.response.rect.shrink2(egui::vec2(GROUP_INSET, 0.0));
        let painter = ui.painter();
        for (shift, color) in [(1.0, GROUP_LIGHT), (0.0, GROUP_DARK)] {
            let _ = painter.rect_stroke(
                rect.translate(egui::vec2(shift, shift)),
                FRAME_RADIUS,
                Stroke::new(HAIRLINE, color),
                egui::StrokeKind::Inside,
            );
        }
    }
    ui.add_space(TIGHT_GAP);
}

/// How far a group's frame is in from the panel's sides (Encore: 9).
const GROUP_INSET: f32 = 9.0;

/// A group's etched edge: a dark line and a light one a pixel to the lower right (Encore: 29 and 78).
const GROUP_DARK: Shade = Shade::gray(29, 169).role(ColorToken::LineBorder);
const GROUP_LIGHT: Shade = Shade::gray(78, 251).role(ColorToken::LineDivider);

/// 表の 1 行全体を押せる範囲にする。`first` と `last` は行の左端と右端のセル。どの列を押しても、右クリックしても、
/// ピックウィップを落としても、その行になる（Encore のプロジェクトパネルと同じ）。マウスが乗った行は枠で示す。
pub(crate) fn table_row(
    ui: &mut egui::Ui,
    id: egui::Id,
    first: egui::Rect,
    last: egui::Rect,
) -> egui::Response {
    table_row_sensing(ui, id, first, last, egui::Sense::click())
}

/// [`table_row`] whose row can also be dragged (the Project panel's rows drop onto folders).
pub(crate) fn table_row_draggable(
    ui: &mut egui::Ui,
    id: egui::Id,
    first: egui::Rect,
    last: egui::Rect,
) -> egui::Response {
    table_row_sensing(ui, id, first, last, egui::Sense::click_and_drag())
}

fn table_row_sensing(
    ui: &mut egui::Ui,
    id: egui::Id,
    first: egui::Rect,
    last: egui::Rect,
    sense: egui::Sense,
) -> egui::Response {
    let gap = ui.spacing().item_spacing.x;
    let rect = first
        .union(last)
        .expand2(egui::vec2(gap * 0.5, ROW_GAP * 0.5));
    // Encore: a thin line under each row (no stripes).
    ui.painter()
        .hline(rect.x_range(), rect.max.y, Stroke::new(HAIRLINE, ROW_LINE));
    let response = ui.interact(rect, id, sense);
    if response.hovered() {
        let _ = ui.painter().rect_stroke(
            rect,
            0.0,
            ui.visuals().widgets.hovered.bg_stroke,
            egui::StrokeKind::Inside,
        );
    }
    response
}

// DiscCraft's palette (M9.91): the one place it makes colours from numbers, as the Craft apps' themes do: the values
// of the Encore look that the tokens' roles fall back to (`Shade`), and the colours of the content (the kinds of
// item, the clips, the pictures of the disc). Everywhere else takes a colour from here or from a token (craft-design-
// lint's ban on egui's raw colour constructors, clippy.toml).

/// The room between the items of `ui` across a row (M9.91): only the theme changes egui's style, as craft-ui sets its
/// own from the tokens. 0 makes them touch.
pub(crate) fn item_gap_x(ui: &mut egui::Ui, gap: f32) {
    ui.spacing_mut().item_spacing.x = gap;
}

/// The room between the items of `ui` down a column; 0 makes the rows touch.
pub(crate) fn item_gap_y(ui: &mut egui::Ui, gap: f32) {
    ui.spacing_mut().item_spacing.y = gap;
}

/// The room inside the buttons of `ui` around their text.
pub(crate) fn button_padding(ui: &mut egui::Ui, padding: egui::Vec2) {
    ui.spacing_mut().button_padding = padding;
}

/// No fade at the edges of the scroll areas of `ui` with more beyond them (Encore's flowchart has none).
pub(crate) fn no_scroll_fade(ui: &mut egui::Ui) {
    ui.spacing_mut().scroll.fade.strength = 0.0;
}

/// White multiplied into a picture as it is drawn: the picture as it is, no tint.
pub(crate) const NO_TINT: Color32 = rgb(255, 255, 255);
/// The content's black, around and behind a picture of the disc (the monitor, the previews, the video output), as a
/// television shows it whatever the interface's theme.
pub(crate) const PICTURE_BLACK: Color32 = rgb(0, 0, 0);
/// The words over a picture's black ("No video", "Shown full screen"): a mid grey that reads on black.
pub(crate) const PICTURE_NOTE: Color32 = gray(160);
/// White over the content (a picture, a clip, a subtitle cue, the dimmed window): a chosen clip's outline, a handle,
/// a count or a value beside the pointer. It reads on any picture, whatever the theme.
pub(crate) const ON_CONTENT: Color32 = rgb(255, 255, 255);
/// Black over the content: a clip's edge, the edge of a colour's swatch, a number on a light badge.
pub(crate) const EDGE_ON_CONTENT: Color32 = rgb(0, 0, 0);
/// A mask's ink, where only the shape counts: the library's shape previews, a picture's mask, text laid out only to be
/// measured.
pub(crate) const MASK: Color32 = rgb(255, 255, 255);

/// An opaque colour of the palette.
#[allow(clippy::disallowed_methods)]
pub(crate) const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// A grey of the palette.
#[allow(clippy::disallowed_methods)]
pub(crate) const fn gray(level: u8) -> Color32 {
    Color32::from_gray(level)
}

/// A see-through colour of the palette, premultiplied.
#[allow(clippy::disallowed_methods)]
pub(crate) const fn rgba_premultiplied(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(r, g, b, a)
}

/// A see-through colour of the palette.
#[allow(clippy::disallowed_methods)]
pub(crate) fn rgba_unmultiplied(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Black, `a` opaque (a shadow, a veil).
#[allow(clippy::disallowed_methods)]
pub(crate) const fn black_alpha(a: u8) -> Color32 {
    Color32::from_black_alpha(a)
}

/// White, `a` opaque (a highlight, a veil).
#[allow(clippy::disallowed_methods)]
pub(crate) fn white_alpha(a: u8) -> Color32 {
    Color32::from_white_alpha(a)
}

#[cfg(test)]
mod tests {
    use super::{ERROR_TEXT, GOOD_TEXT, Shade, Status, WARNING_TEXT, elide_parts};

    /// A colour as seen with protanopia, deuteranopia or tritanopia (Machado, Oliveira and Fernandes 2009, severity
    /// 1, on linear RGB).
    fn simulated(color: [u8; 3], matrix: [[f64; 3]; 3]) -> [f64; 3] {
        let lin = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let l = color.map(lin);
        let mut out = [0.0; 3];
        for (row, value) in matrix.iter().zip(out.iter_mut()) {
            *value = (row[0] * l[0] + row[1] * l[1] + row[2] * l[2]).clamp(0.0, 1.0);
        }
        out
    }

    /// CIELAB of a linear RGB colour (D65).
    fn lab([r, g, b]: [f64; 3]) -> [f64; 3] {
        let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
        let f = |t: f64| {
            if t > 0.008856 {
                t.cbrt()
            } else {
                7.787 * t + 16.0 / 116.0
            }
        };
        [
            116.0 * f(y) - 16.0,
            500.0 * (f(x) - f(y)),
            200.0 * (f(y) - f(z)),
        ]
    }

    /// M6.1089 (GitHub PR #138): a long text beside its mark goes on in the lines below, as a plain label there does: it ran
    /// out of the dialog (Build Failed, the results of a check). Where the row of text is not to be folded, it is not.
    #[test]
    fn a_long_text_beside_its_mark_is_folded_as_a_plain_label_is() {
        const WIDTH: f32 = 300.0;
        let long = "The file cannot be read. ".repeat(12);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let row = ui.text_style_height(&egui::TextStyle::Body);
            ui.vertical(|ui| {
                ui.set_max_width(WIDTH);
                let text = super::status_label(ui, Status::Error, long.as_str());
                assert!(text.rect.height() > row * 3.0, "{:?}", text.rect);
                assert!(ui.min_rect().width() <= WIDTH + 1.0, "{:?}", ui.min_rect());
            });
            ui.horizontal(|ui| {
                let text = super::status_label(ui, Status::Error, long.as_str());
                assert!(text.rect.height() < row * 2.0, "{:?}", text.rect);
            });
        });
        output.textures_delta.clear();
    }

    /// The error, warning and good colours stay far apart (ΔE 30 or more) for each kind of colour vision, in both
    /// looks (M6.481).
    #[test]
    fn the_status_colours_read_for_every_kind_of_colour_vision() {
        const KINDS: [(&str, [[f64; 3]; 3]); 3] = [
            (
                "protanopia",
                [
                    [0.152286, 1.052583, -0.204868],
                    [0.114503, 0.786281, 0.099216],
                    [-0.003882, -0.048116, 1.051998],
                ],
            ),
            (
                "deuteranopia",
                [
                    [0.367322, 0.860646, -0.227968],
                    [0.280085, 0.672501, 0.047413],
                    [-0.011820, 0.042940, 0.968881],
                ],
            ),
            (
                "tritanopia",
                [
                    [1.255528, -0.076749, -0.178779],
                    [-0.078411, 0.930809, 0.147602],
                    [0.004733, 0.691367, 0.303900],
                ],
            ),
        ];
        let rgb = |shade: Shade, light: bool| {
            let c = shade.pick(light);
            [c.r(), c.g(), c.b()]
        };
        for light in [false, true] {
            for (a, b) in [(ERROR_TEXT, WARNING_TEXT), (ERROR_TEXT, GOOD_TEXT)] {
                for (kind, matrix) in KINDS {
                    let (pa, pb) = (
                        lab(simulated(rgb(a, light), matrix)),
                        lab(simulated(rgb(b, light), matrix)),
                    );
                    let distance = pa
                        .iter()
                        .zip(pb.iter())
                        .map(|(x, y)| (x - y).powi(2))
                        .sum::<f64>()
                        .sqrt();
                    assert!(
                        distance >= 30.0,
                        "{kind}, light {light}: {:?} and {:?} are only {distance:.1} apart",
                        rgb(a, light),
                        rgb(b, light)
                    );
                }
            }
        }
        // The check's severities.
        assert_eq!(Status::of_severity("Error"), Some(Status::Error));
        assert_eq!(Status::of_severity("warning"), Some(Status::Warning));
        assert_eq!(Status::of_severity("info"), None);
    }

    #[test]
    fn text_is_shortened_as_encore_does() {
        // Fits: shown whole.
        assert_eq!(elide_parts(&[5.0; 10], 9.0, 50.0), None);
        // The first 7, "..." and as much of the end as fits: 35 + 9 leaves 16, three of the end.
        assert_eq!(elide_parts(&[5.0; 20], 9.0, 60.0), Some((7, 3)));
        // No room for any of the end after the first 7: "..." and the end alone.
        assert_eq!(elide_parts(&[10.0; 14], 9.0, 79.0), Some((0, 7)));
        // Not even "..." and one character: only "...".
        assert_eq!(elide_parts(&[10.0; 3], 9.0, 12.0), Some((0, 0)));
        assert_eq!(elide_parts(&[10.0; 3], 9.0, f32::NAN), Some((0, 0)));
        // Shorter than 7: the head is what there is.
        assert_eq!(elide_parts(&[10.0; 5], 9.0, 49.0), Some((0, 4)));
        // M6.1001: letters with a vowel sign after each: no sign at the start of the end, none cut from the head.
        let signs: Vec<f32> = [10.0, 0.0].repeat(12);
        assert_eq!(elide_parts(&signs, 9.0, 85.0), Some((8, 6)));
        assert_eq!(elide_parts(&signs, 9.0, 45.0), Some((0, 6)));
    }
}
