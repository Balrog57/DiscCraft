//! Menu and button document model.

use crate::ids::{AssetId, MenuId};
use crate::io::ProjectError;
use crate::link::Link;
use crate::model::{DiscSettings, Project, VideoStandard};
use serde::{Deserialize, Serialize};

/// Maximum number of buttons on one menu.
pub const MAX_BUTTONS: usize = 36;
/// The most buttons a 16:9 DVD menu has for a 4:3 television's letterboxed picture: its second button group shares
/// the highlight's 36 entries with the first (Encore keeps 18 buttons of a 16:9 menu).
pub const LETTERBOX_MOST_BUTTONS: usize = 18;

/// Longest time a still menu can stay before its end action, in seconds (a DVD cell's still time).
pub const MAX_MENU_SECONDS: u32 = 254;

/// The length of a menu whose motion buttons play over a still background without audio, when it has no
/// duration of its own (Encore sets デュレーション to 15 seconds when モーションボタン is ticked).
pub const MOTION_BUTTONS_SECONDS: u32 = 15;

/// Longest loop of a still menu with audio and no duration, in seconds (the audio is cut there). A motion menu loops its video's
/// length (1 to 30 seconds) and the audio follows it.
pub const MAX_MENU_AUDIO_SECONDS: u32 = 120;

/// The longest side a rectangle or a content box is read with from a file (over twice the largest frame's, 1920): a
/// damaged project's 65,535 would ask the drawing for buffers of gigabytes (M6.995).
pub const MAX_RECT_SIDE: u16 = 4096;

/// A side read from a file, at most [`MAX_RECT_SIDE`].
pub(crate) fn side_in_reason<'de, D: serde::Deserializer<'de>>(from: D) -> Result<u16, D::Error> {
    Ok(u16::deserialize(from)?.min(MAX_RECT_SIDE))
}

/// Rectangle in menu frame coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rect {
    /// Left edge.
    pub x: u16,
    /// Top edge.
    pub y: u16,
    /// Width.
    #[serde(deserialize_with = "side_in_reason")]
    pub w: u16,
    /// Height.
    #[serde(deserialize_with = "side_in_reason")]
    pub h: u16,
}

/// Menu background.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MenuBackground {
    /// Solid color background.
    Color {
        /// RGB color.
        color: [u8; 3],
    },
    /// Image background.
    Image {
        /// Image asset id.
        asset: AssetId,
    },
    /// Motion background: the first `seconds` of a video asset, looped (motion menu).
    Video {
        /// Video asset id.
        asset: AssetId,
        /// Loop length in seconds (1..=30).
        seconds: u32,
        /// The layered document (PSD) the menu was made from, drawn over the video (M6.402, as Encore draws a PSD
        /// menu given a video: the video takes the place of the PSD's bottom layer, its background, and the other
        /// layers stay over it; DiscCraft replaced the whole PSD with the video).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layers: Option<AssetId>,
    },
}

impl MenuBackground {
    /// The layered document (PSD or PhotoCraft file) the menu is made from: its still background, or the layers over
    /// its motion video (M6.402). Whether the asset is such a document is the caller's to check.
    pub fn document(&self) -> Option<AssetId> {
        match self {
            MenuBackground::Image { asset } => Some(*asset),
            MenuBackground::Video { layers, .. } => *layers,
            MenuBackground::Color { .. } => None,
        }
    }

    /// The background with `document` as the menu's layered document: over the motion video when there is one, else
    /// the still background (M6.402: taking in an edited PSD keeps a motion menu's video).
    pub fn with_document(&self, document: AssetId) -> MenuBackground {
        match self {
            MenuBackground::Video { asset, seconds, .. } => MenuBackground::Video {
                asset: *asset,
                seconds: *seconds,
                layers: Some(document),
            },
            MenuBackground::Image { .. } | MenuBackground::Color { .. } => {
                MenuBackground::Image { asset: document }
            }
        }
    }
}

impl Default for MenuBackground {
    fn default() -> Self {
        Self::Color {
            color: [32, 32, 64],
        }
    }
}

/// Menu button.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Button {
    /// Internal name.
    #[serde(default)]
    pub name: String,
    /// Visible label.
    #[serde(default)]
    pub label: String,
    /// Button rectangle.
    #[serde(default)]
    pub rect: Rect,
    /// Navigation target.
    #[serde(default)]
    pub link: Link,
    /// Whether moving the highlight onto the button already activates it (no Enter needed).
    #[serde(default)]
    pub auto_activate: bool,
    /// Where to go when the title this button plays has finished, instead of that title's end action (Encore's
    /// button Override). Used when the link plays a title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_link: Option<Link>,
    /// Which highlight group of the menu's colour set draws this button (1 to 3; Encore's button "Highlight").
    #[serde(
        default = "default_highlight_group",
        skip_serializing_if = "is_default_highlight_group"
    )]
    pub highlight_group: u8,
    /// Encore's "Sync Button Text and Name": the name follows the button text.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub sync_name: bool,
    /// Encore's "Set Name from Link": the name follows the link's target.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub name_from_link: bool,
    /// Hand-set routing (up, down, left, right; one-based button numbers, 0 = nowhere), used when the menu does
    /// not route automatically. `None` keeps the automatic routing for this button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routes: Option<[u8; 4]>,
    /// The audio track (1 to 8) the button selects before it jumps (Encore's link dialog "Audio"); `None` leaves
    /// the player's choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<u8>,
    /// The subtitle the button selects before it jumps (Encore's link dialog "Subtitle").
    #[serde(
        default,
        skip_serializing_if = "crate::model::SubtitleDefault::is_no_change"
    )]
    pub subtitle: crate::model::SubtitleDefault,
    /// A drop shadow behind the button's text (Encore's Object ▸ Drop Shadow…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<DropShadow>,
    /// The layer effects of the button's text (M6.342: a stroke, glows, a bevel, a colour over it), as an image's
    /// or a shape's.
    #[serde(
        default,
        skip_serializing_if = "crate::effects::LayerEffects::is_empty"
    )]
    pub effects: crate::effects::LayerEffects,
    /// What the button is for (Encore's button 種類: normal / chapter / next / previous / main).
    #[serde(default, skip_serializing_if = "ButtonKind::is_normal")]
    pub kind: ButtonKind,
    /// Encore's "Create Text Subpicture": the highlight takes the shape of the button's text (off: a frame around
    /// the button). New buttons have it on, as in Encore; a button without text keeps the frame.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub text_subpicture: bool,
    /// A video played after the button is activated, before its link (Encore's button Transition tab). A build
    /// turns it into a hidden title whose end action is the link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<AssetId>,
    /// Character formatting of the button's text (Encore's Character panel on the button's text layer).
    #[serde(default, skip_serializing_if = "TextFormat::is_default")]
    pub label_format: TextFormat,
    /// Font style of the button's text ("Bold", ...); `None` is the regular face of the menu's label font.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_font_style: Option<String>,
    /// Mirrored or turned (Encore's Object ▸ Flip / Rotate).
    #[serde(default, skip_serializing_if = "Orientation::is_identity")]
    pub orientation: Orientation,
    /// The button's video thumbnail (Encore's `(%)` layer): the part of the button that shows the video its link
    /// plays (see [`crate::ThumbnailArea`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<crate::thumbnail::ThumbnailArea>,
    /// The button's own subpicture (a PSD button's `(=1)` / `(=2)` / `(=3)` layers): its highlight, before a text
    /// subpicture or the frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpicture: Option<crate::subpicture::Subpicture>,
    /// Where the button's text is moved from its place in the button's content box, in frame pixels (x, y), before
    /// the content is turned: Encore's Direct Select tool moving the text layer of the button set.
    #[serde(default, skip_serializing_if = "is_zero_offset")]
    pub label_offset: [i16; 2],
    /// Where the button's video thumbnail is moved from its place, in frame pixels, before the content is turned
    /// (the Direct Select tool on Encore's `(%)` layer).
    #[serde(default, skip_serializing_if = "is_zero_offset")]
    pub thumbnail_offset: [i16; 2],
    /// The box the button's own content (its text, video thumbnail and subpicture) is laid out in and turned about,
    /// relative to `rect`'s top-left corner, when the content was moved out of the button or turned by a free angle
    /// (Encore's button set, whose bounds are its layers'): `rect` is then the area the content covers, which the
    /// highlight and the remote use. `None`: the content box is `rect` itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<ContentBox>,
    /// Hidden (Encore's eye on the button set in the Layers panel): its text and video thumbnail are not drawn in
    /// the menu viewer nor on the disc; it stays a button (its highlight and links work).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Locked (Encore's lock in the Layers panel): cannot be picked or moved in the menu viewer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// The PSD layer id (`lyid`) of the `(+)` group the button was made from (M10.49): when the PSD is edited
    /// outside and taken in again, the group with this id is this button, whatever its name now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub psd_layer: Option<u32>,
}

/// A button's content box relative to its rectangle's top-left corner (see [`Button::body`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ContentBox {
    /// Left edge from the rectangle's left edge (negative: to the left of it).
    pub x: i16,
    /// Top edge from the rectangle's top edge.
    pub y: i16,
    /// Width.
    #[serde(deserialize_with = "side_in_reason")]
    pub w: u16,
    /// Height.
    #[serde(deserialize_with = "side_in_reason")]
    pub h: u16,
}

fn is_zero_offset(offset: &[i16; 2]) -> bool {
    *offset == [0, 0]
}

impl Button {
    /// Whether the button selects an audio or subtitle track when it is activated.
    pub fn selects_streams(&self) -> bool {
        self.audio.is_some() || self.subtitle != crate::model::SubtitleDefault::NoChange
    }
}

/// Menu document object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Menu {
    /// Shared object id.
    pub id: MenuId,
    /// Display name.
    pub name: String,
    /// Background.
    #[serde(default)]
    pub background: MenuBackground,
    /// Text color.
    #[serde(default = "default_text_color")]
    pub text_color: [u8; 3],
    /// Highlight color.
    #[serde(default = "default_highlight_color")]
    pub highlight_color: [u8; 3],
    /// Buttons.
    #[serde(default)]
    pub buttons: Vec<Button>,
    /// Default button index.
    #[serde(default)]
    pub default_button: u32,
    /// What happens when a still menu's duration is over, or a motion menu has played once. Not set keeps the
    /// menu on screen (a motion menu loops).
    #[serde(default)]
    pub end_action: Link,
    /// Where to go when the title the end action plays has finished, instead of that title's end action
    /// (Encore's menu Override). Used when the end action plays a title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_link: Option<Link>,
    /// How long a still menu stays before its end action, in seconds (1 to [`MAX_MENU_SECONDS`]). `None` holds
    /// it until a button is pressed. With audio, how long one play is (M6.899).
    #[serde(default)]
    pub duration_seconds: Option<u32>,
    /// Audio played with the menu (looped with it). A still menu with audio and no duration loops for the audio's
    /// length, up to [`MAX_MENU_AUDIO_SECONDS`].
    #[serde(default)]
    pub audio: Option<AssetId>,
    /// Text objects drawn into the menu picture (Encore's text tool), under the buttons.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<MenuText>,
    /// Remote operations prohibited while the menu is shown (DVD).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prohibited_ops: Vec<crate::UserOp>,
    /// Font family of the button texts; `None` uses the default Japanese font.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_font: Option<String>,
    /// Free description (kept in the project only).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// 16:9 (anamorphic) menu instead of 4:3 (Encore's menu aspect ratio). A DVD's menus all share the first
    /// menu's aspect ratio.
    #[serde(default, skip_serializing_if = "is_false")]
    pub widescreen: bool,
    /// Guides in the menu viewer (editing help only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<Guide>,
    /// Graphic layers (images and shapes), bottom to top: over the background, under the texts and buttons.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub graphics: Vec<crate::graphic::MenuGraphic>,
    /// The colour set (three highlight groups); `None` uses the highlight colour for all groups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_set: Option<ColorSet>,
    /// Encore's "Automatically Route Buttons": the remote's arrows follow the layout. Off, each button's own
    /// `routes` apply.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub auto_route: bool,
    /// Encore's menu "Offset": the remote's number keys count the buttons from `button_offset + 1` (a second
    /// page of chapters can start at 7). 0 to [`MAX_BUTTON_OFFSET`].
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub button_offset: u8,
    /// Encore's "Set as Blu-ray Pop-up Menu": on a Blu-ray disc, a timeline whose remote menu is this menu shows it
    /// as a pop-up over the video. Off (and on DVD), the remote menu goes to the menu.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub popup: bool,
    /// Encore's 背景タイムライン / 背景フレーム: the editor shows the pop-up menu over this timeline's picture at
    /// this time (the disc does not use it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub popup_background: Option<PopupBackground>,
    /// How many times a motion menu plays before its end action (Encore's ループ回数). `None` keeps the earlier
    /// rule: once when there is an end action, forever when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loops: Option<MenuLoops>,
    /// Encore's ループポイント: a motion menu plays from the start once, then loops from here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_point: Option<crate::Tick>,
    /// Encore's モーションボタン: the buttons' video thumbnails play (all of them; Encore cannot choose per button),
    /// which makes the menu a motion menu.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub animate_buttons: bool,
    /// Encore's ハイライトをリッチカラーで書き出し: a Blu-ray menu's highlights are 8-bit images (256 colours) that keep
    /// the smooth edges of their shapes, instead of two-bit subpicture colours. DVD highlights stay two-bit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rich_highlights: bool,
    /// The colours of a PSD menu's subpicture layers (`(=1)` to `(=3)`) of its first button that has them: Encore's
    /// automatic colour set draws highlight group 1 in them (see [`Menu::color_set_or_default`]).
    #[serde(default, skip_serializing_if = "no_colors")]
    pub subpicture_colors: [Option<[u8; 3]>; 3],
    /// The layer colours of the next button whose colours differ (M6.336): Encore's automatic colour set draws
    /// highlight group 2 in them, and that button and those with the same colours are in group 2.
    #[serde(default, skip_serializing_if = "no_colors")]
    pub second_subpicture_colors: [Option<[u8; 3]>; 3],
    /// Encore's menu pages: the first page this menu is a later page of (`None` for a menu of its own).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_of: Option<MenuId>,
    /// The page of its PSD background this menu shows (M10.27, Encore's `(#)` layer groups): the background is
    /// then the PSD's layers outside the pages and its buttons, and the menu draws over it page 0 (the top level's
    /// `(+)` groups) or page n (the n-th `(#)` group, the lowest first); a page the PSD does not have
    /// ([`NO_PSD_PAGE`] for a page added later) draws nothing over it. `None`: the PSD drawn whole, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub psd_page: Option<u16>,
}

/// The most times a motion menu can be set to play (Encore's list goes to 1024; any number can be typed).
pub const MAX_MENU_LOOPS: u16 = 9999;

/// How many times a motion menu plays (Encore's ループ回数).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MenuLoops {
    /// Once (Encore's なし: no repeat).
    Once,
    /// This many times in all (2 to [`MAX_MENU_LOOPS`]), then the end action.
    Times(u16),
    /// Forever (Encore's 無限): the end action is never reached.
    Forever,
}

/// Where the editor shows a pop-up menu (Encore's 背景タイムライン and 背景フレーム).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PopupBackground {
    /// The timeline whose picture is under the menu.
    pub timeline: crate::ids::TimelineId,
    /// The time of the picture in the timeline.
    #[serde(default)]
    pub time: crate::Tick,
}

/// The largest button number offset (36 button numbers on a DVD menu).
pub const MAX_BUTTON_OFFSET: u8 = 35;

fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// The most text objects on one menu.
pub const MAX_MENU_TEXTS: usize = 64;
/// The longest text of a text object, in characters.
pub const MAX_TEXT_CHARS: usize = 1000;
/// The smallest text size, in pixels.
pub const MIN_TEXT_SIZE: u16 = 8;
/// The largest text size, in pixels.
pub const MAX_TEXT_SIZE: u16 = 200;
/// The size of a new text object, in pixels.
pub const DEFAULT_TEXT_SIZE: u16 = 32;

/// Farthest a drop shadow is moved from its object (pixels).
pub const MAX_SHADOW_DISTANCE: u8 = 100;
/// Widest blur of a drop shadow (pixels).
pub const MAX_SHADOW_SIZE: u8 = 100;

/// A drop shadow behind a text, a button's text or a graphic (Encore's Object ▸ Drop Shadow…).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DropShadow {
    /// The shadow's colour.
    pub color: [u8; 3],
    /// Opacity in per cent (0 to 100).
    pub opacity: u8,
    /// Where the light comes from, in degrees counter-clockwise from the right (0 to 359); the shadow falls
    /// the opposite way (120 = light from the upper left, shadow to the lower right).
    pub angle: u16,
    /// How far the shadow is moved, in pixels (0 to [`MAX_SHADOW_DISTANCE`]).
    pub distance: u8,
    /// How wide the shadow's edge is, in pixels (0 to [`MAX_SHADOW_SIZE`]).
    pub size: u8,
    /// How much of the size is solid before the edge softens, in per cent (0 to 100).
    pub spread: u8,
}

impl Default for DropShadow {
    /// Encore's defaults: black, 75 %, 120 degrees, 5 pixels, 5 pixels, 0 %.
    fn default() -> Self {
        Self {
            color: [0, 0, 0],
            opacity: 75,
            angle: 120,
            distance: 5,
            size: 5,
            spread: 0,
        }
    }
}

impl DropShadow {
    /// How far the shadow is moved right and down, in whole pixels.
    pub fn offset(&self) -> (i32, i32) {
        let radians = f64::from(self.angle % 360).to_radians();
        let distance = f64::from(self.distance.min(MAX_SHADOW_DISTANCE));
        let dx = (-radians.cos() * distance).round();
        let dy = (radians.sin() * distance).round();
        // Both are within ±100, so the casts cannot truncate.
        (dx as i32, dy as i32)
    }

    /// Whether every value is in range.
    pub fn is_valid(&self) -> bool {
        self.opacity <= 100
            && self.angle < 360
            && self.distance <= MAX_SHADOW_DISTANCE
            && self.size <= MAX_SHADOW_SIZE
            && self.spread <= 100
    }
}

/// A text object on a menu: drawn into the menu picture, not a button (Encore's text tool).
/// The [`Menu::psd_page`] of a page that shows only the layers a PSD's pages share (a page added to a menu shown by
/// page, M10.27).
pub const NO_PSD_PAGE: u16 = u16::MAX;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuText {
    /// The text. Line breaks start new lines.
    pub text: String,
    /// Left edge of the text, in frame pixels.
    pub x: u16,
    /// Top edge of the text, in frame pixels.
    pub y: u16,
    /// Text size in pixels ([`MIN_TEXT_SIZE`] to [`MAX_TEXT_SIZE`]).
    #[serde(default = "default_text_size")]
    pub size: u16,
    /// Its own colour; `None` uses the menu's text colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
    /// Font family; `None` (or a font this computer does not have) uses the default Japanese font.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Style of the family ("Bold", "Light", ...; Encore's font style); `None` is the regular face. A style the
    /// family does not have uses its nearest weight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_style: Option<String>,
    /// Character and paragraph formatting (Encore's Character panel).
    #[serde(default, skip_serializing_if = "TextFormat::is_default")]
    pub format: TextFormat,
    /// A drop shadow behind the text (Encore's Object ▸ Drop Shadow…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<DropShadow>,
    /// Its layer effects (M6.342: a stroke, glows, a bevel, a colour over it), as an image's or a shape's.
    #[serde(
        default,
        skip_serializing_if = "crate::effects::LayerEffects::is_empty"
    )]
    pub effects: crate::effects::LayerEffects,
    /// Mirrored or turned (Encore's Object ▸ Flip / Rotate).
    #[serde(default, skip_serializing_if = "Orientation::is_identity")]
    pub orientation: Orientation,
    /// Written top to bottom (Encore's Vertical Text tool): Japanese characters upright, other runs (Latin letters,
    /// digits) turned a quarter clockwise; each line is a column, the columns run right to left.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vertical: bool,
    /// Paragraph text (Encore: a box drawn with the text tool): the width in frame pixels at which the lines
    /// wrap ([`MIN_TEXT_BOX`] to [`MAX_TEXT_BOX`]); for vertical text, the height at which the columns do.
    /// `None` is point text: lines break only where the text has line breaks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub box_width: Option<u16>,
    /// A paragraph text's box height in frame pixels ([`MIN_TEXT_BOX`] to [`MAX_TEXT_BOX`]; for vertical text, how
    /// wide its columns may reach): the lines (columns) that do not fit are not drawn (Encore's overset text).
    /// `None`: as tall as its lines. Only a text with a [`MenuText::box_width`] has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub box_height: Option<u16>,
    /// Hidden (Encore's eye in the Layers panel): not drawn in the menu viewer nor on the disc.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Locked (Encore's lock in the Layers panel): cannot be picked or moved in the menu viewer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// Characters with formatting of their own (M6.389: Encore's Character panel on characters selected with the
    /// text tool), in order and apart; see [`crate::TextSpan`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<crate::TextSpan>,
    /// One frame of a text threaded through several paragraph boxes (M6.766, GitHub #97): the lines that do not
    /// fit a frame go on in the next. `None`: a text on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<TextThread>,
}

/// Where a text frame is in a threaded text (M6.766): the frames that share an `id` show one text in the order of
/// their `part`. The first frame holds the whole text and its character formatting; each later frame holds the
/// text from where it starts (`from`), which DiscCraft writes again whenever the text flows anew (after every
/// edit), so that each frame draws, prints and exports as a text of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextThread {
    /// The thread this frame belongs to (one per threaded text in the menu).
    pub id: u32,
    /// The frame's place in the thread: 0 is the first.
    pub part: u16,
    /// Where the frame's text starts in the first frame's, in characters.
    #[serde(default)]
    pub from: u32,
}

/// The narrowest and the widest box of a paragraph text, frame pixels.
pub const MIN_TEXT_BOX: u16 = 16;
/// See [`MIN_TEXT_BOX`].
pub const MAX_TEXT_BOX: u16 = 4096;

/// Character and paragraph formatting of a [`MenuText`] (the parts of Encore's Character panel DiscCraft draws):
/// faux bold / italic, underline, strikethrough, caps, alignment, tracking, leading, kerning and baseline shift.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TextFormat {
    /// Faux bold.
    pub bold: bool,
    /// Faux italic.
    pub italic: bool,
    /// Underline.
    pub underline: bool,
    /// Strikethrough.
    pub strikethrough: bool,
    /// All caps / small caps.
    pub caps: TextCaps,
    /// Line alignment of a multi-line text.
    pub align: TextAlign,
    /// Tracking in 1/1000 em ([`MIN_TRACKING`] to [`MAX_TRACKING`]).
    pub tracking: i16,
    /// Encore's 行送り: the baselines of the lines (the columns of a vertical text) this many pixels apart
    /// ([`MIN_LINE_PITCH`] to [`MAX_LINE_PITCH`]); `None`: 自動, [`AUTO_LEADING`] of the size.
    pub line_pitch: Option<u16>,
    /// Extra line spacing in pixels on top of the line pitch ([`MIN_LEADING`] to [`MAX_LEADING`]; from before the
    /// line pitch, M6.313).
    pub leading: i16,
    /// Metric kerning from the font (Encore's カーニング: メトリクス); off: [`TextFormat::manual_kerning`].
    pub kerning: bool,
    /// Encore's カーニング set to a number (M6.344): with metric kerning off, the room between every two characters
    /// changed by this many 1/1000 em ([`MIN_TRACKING`] to [`MAX_TRACKING`]; 0: none).
    #[serde(skip_serializing_if = "is_zero_i16")]
    pub manual_kerning: i16,
    /// Baseline shift in pixels, positive up ([`MIN_BASELINE`] to [`MAX_BASELINE`]).
    pub baseline: i16,
    /// Vertical scale in per cent ([`MIN_TEXT_SCALE`] to [`MAX_TEXT_SCALE`]; Encore's 垂直比率).
    pub vertical_scale: u16,
    /// Horizontal scale in per cent ([`MIN_TEXT_SCALE`] to [`MAX_TEXT_SCALE`]; Encore's 水平比率).
    pub horizontal_scale: u16,
    /// Superscript or subscript: the text set smaller, above or below where it would sit.
    pub script: TextScript,
    /// How the text's edges are smoothed (Encore's アンチエイリアス).
    pub antialias: TextAntialias,
    /// Encore's 詰め (tsume), 0 to [`MAX_TSUME`] per cent: how much of the blank around Japanese characters is
    /// taken out.
    pub tsume: u8,
    /// Encore's 文字組み (mojikumi): how wide full-width punctuation is set.
    pub mojikumi: TextMojikumi,
    /// Encore's 禁則処理 (kinsoku): where the lines of a paragraph text may not break.
    pub kinsoku: TextKinsoku,
    /// Encore's 禁則方法: how a line that would break where kinsoku forbids is set instead.
    pub kinsoku_method: TextKinsokuMethod,
    /// Encore's ぶら下がり: a full-width comma or full stop that does not fit at the end of a line hangs past it
    /// instead of going to the next line.
    pub hanging_punctuation: bool,
}

/// Encore's 禁則方法: how a paragraph text keeps a forbidden character off the head of a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextKinsokuMethod {
    /// The characters are taken into the line above when their blank room makes way for them, else the
    /// character before them goes down with them (追い込み優先; Encore's default).
    #[default]
    PushInFirst,
    /// The character before them goes down with them; only when the line has no place to break are they taken
    /// into it (追い出し優先).
    PushOutFirst,
    /// The character before them always goes down with them (追い出しのみ).
    PushOutOnly,
}

impl TextKinsokuMethod {
    /// Every choice, in Encore's order.
    pub const ALL: [TextKinsokuMethod; 3] = [
        TextKinsokuMethod::PushInFirst,
        TextKinsokuMethod::PushOutFirst,
        TextKinsokuMethod::PushOutOnly,
    ];

    /// The name in command parameters.
    pub fn as_str(self) -> &'static str {
        match self {
            TextKinsokuMethod::PushInFirst => "pushInFirst",
            TextKinsokuMethod::PushOutFirst => "pushOutFirst",
            TextKinsokuMethod::PushOutOnly => "pushOutOnly",
        }
    }

    /// Parses a command parameter.
    pub fn parse(text: &str) -> Option<TextKinsokuMethod> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == text)
    }
}

/// Encore's 禁則処理 (kinsoku) sets: the characters a line of a paragraph text does not start or end with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextKinsoku {
    /// No such rule (なし).
    None,
    /// No line starts with a closing bracket or a punctuation mark, none ends with an opening bracket (弱い禁則).
    Weak,
    /// As [`TextKinsoku::Weak`], and no line starts with a small kana or the long vowel mark (強い禁則; Encore's
    /// default).
    #[default]
    Strong,
}

impl TextKinsoku {
    /// Every choice, in Encore's order.
    pub const ALL: [TextKinsoku; 3] = [TextKinsoku::None, TextKinsoku::Strong, TextKinsoku::Weak];

    /// The name in command parameters.
    pub fn as_str(self) -> &'static str {
        match self {
            TextKinsoku::None => "none",
            TextKinsoku::Weak => "weak",
            TextKinsoku::Strong => "strong",
        }
    }

    /// Parses a command parameter.
    pub fn parse(text: &str) -> Option<TextKinsoku> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == text)
    }
}

/// The most tsume, per cent.
pub const MAX_TSUME: u8 = 100;

/// Encore's 文字組み (mojikumi) sets: how much room full-width punctuation (、。「」（） and the like) takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextMojikumi {
    /// As the font sets it (なし).
    #[default]
    None,
    /// Every full-width punctuation mark at half width (約物半角).
    PunctuationHalf,
    /// A punctuation mark that ends a line at half width (行末約物半角).
    LineEndHalf,
    /// A punctuation mark that ends a line at full width (行末約物全角): as the font sets it.
    LineEndFull,
    /// Every punctuation mark at full width (約物全角): as the font sets it.
    PunctuationFull,
}

impl TextMojikumi {
    /// Every choice, in Encore's order.
    pub const ALL: [TextMojikumi; 5] = [
        TextMojikumi::None,
        TextMojikumi::PunctuationHalf,
        TextMojikumi::LineEndHalf,
        TextMojikumi::LineEndFull,
        TextMojikumi::PunctuationFull,
    ];

    /// The name in command parameters.
    pub fn as_str(self) -> &'static str {
        match self {
            TextMojikumi::None => "none",
            TextMojikumi::PunctuationHalf => "punctuationHalf",
            TextMojikumi::LineEndHalf => "lineEndHalf",
            TextMojikumi::LineEndFull => "lineEndFull",
            TextMojikumi::PunctuationFull => "punctuationFull",
        }
    }

    /// Parses a command parameter.
    pub fn parse(text: &str) -> Option<TextMojikumi> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == text)
    }
}

impl Default for TextFormat {
    fn default() -> Self {
        Self {
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            caps: TextCaps::Normal,
            align: TextAlign::Left,
            tracking: 0,
            line_pitch: None,
            leading: 0,
            kerning: true,
            manual_kerning: 0,
            baseline: 0,
            vertical_scale: 100,
            horizontal_scale: 100,
            script: TextScript::Normal,
            antialias: TextAntialias::Crisp,
            tsume: 0,
            mojikumi: TextMojikumi::None,
            kinsoku: TextKinsoku::Strong,
            kinsoku_method: TextKinsokuMethod::PushInFirst,
            hanging_punctuation: false,
        }
    }
}

impl TextFormat {
    /// How far apart the baselines of the lines (the columns of a vertical text) are at `size` pixels: Encore's
    /// 行送り (自動: [`AUTO_LEADING`] of the size), with the extra leading; never less than nothing.
    pub fn line_pitch_at(&self, size: f32) -> f32 {
        let pitch = self.line_pitch.map_or(size * AUTO_LEADING, f32::from);
        (pitch + f32::from(self.leading)).max(0.0)
    }
}

/// How a text's edges are smoothed (Encore's anti-aliasing list).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextAntialias {
    /// Hard edges: every pixel is either text or not.
    None,
    /// The plain smoothed edge (Encore's default, 鮮明).
    #[default]
    Crisp,
    /// Heavier: edge pixels are filled more (強く).
    Strong,
    /// Softer: the edge is spread over a little more (滑らかに).
    Smooth,
    /// Sharper: the edge is narrowed (シャープ).
    Sharp,
}

impl TextAntialias {
    /// Every choice, in Encore's order.
    pub const ALL: [TextAntialias; 5] = [
        TextAntialias::None,
        TextAntialias::Crisp,
        TextAntialias::Strong,
        TextAntialias::Smooth,
        TextAntialias::Sharp,
    ];

    /// The name in command parameters.
    pub fn as_str(self) -> &'static str {
        match self {
            TextAntialias::None => "none",
            TextAntialias::Crisp => "crisp",
            TextAntialias::Strong => "strong",
            TextAntialias::Smooth => "smooth",
            TextAntialias::Sharp => "sharp",
        }
    }

    /// Parses a command parameter.
    pub fn parse(text: &str) -> Option<TextAntialias> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == text)
    }
}

/// Smallest vertical or horizontal text scale (per cent).
pub const MIN_TEXT_SCALE: u16 = 1;
/// Largest vertical or horizontal text scale (per cent).
pub const MAX_TEXT_SCALE: u16 = 1000;

/// Superscript / subscript of a text (Encore's Character panel T¹ / T₁).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextScript {
    /// On the line.
    #[default]
    Normal,
    /// Smaller, raised.
    Superscript,
    /// Smaller, lowered.
    Subscript,
}

impl TextScript {
    /// Every choice.
    pub const ALL: [TextScript; 3] = [
        TextScript::Normal,
        TextScript::Superscript,
        TextScript::Subscript,
    ];

    /// The name in command parameters.
    pub fn as_str(self) -> &'static str {
        match self {
            TextScript::Normal => "normal",
            TextScript::Superscript => "superscript",
            TextScript::Subscript => "subscript",
        }
    }

    /// Parses a command parameter.
    pub fn parse(text: &str) -> Option<TextScript> {
        Self::ALL.into_iter().find(|script| script.as_str() == text)
    }
}

/// How an object is mirrored and turned (Encore's Object ▸ Flip Horizontal / Flip Vertical / Rotate ▸ and its
/// Rotate tool): first mirrored left to right when `flip`, then turned `turns` quarter turns clockwise about its
/// centre, then turned `angle` more about the same centre.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Orientation {
    /// Mirrored left to right (before the turns).
    pub flip: bool,
    /// Quarter turns clockwise (0 to 3).
    pub turns: u8,
    /// A free turn clockwise on screen after the quarter turns, in tenths of a degree (-1799 to 1800; Encore's
    /// Rotate tool). The object's own box (its position and size) stays as it is; it is drawn turned about the
    /// box's centre.
    #[serde(skip_serializing_if = "is_zero_angle")]
    pub angle: i16,
}

fn is_zero_i16(value: &i16) -> bool {
    *value == 0
}

fn is_zero_angle(angle: &i16) -> bool {
    *angle == 0
}

/// `tenths` of a degree as the same turn within -1799 to 1800.
pub fn normalized_angle(tenths: i32) -> i16 {
    let turn = tenths.rem_euclid(3600);
    let signed = if turn > 1800 { turn - 3600 } else { turn };
    i16::try_from(signed).unwrap_or(0)
}

/// The frame rectangle `rect` covers when it is turned by `angle` (tenths of a degree) about the point `pivot`: the
/// bounds of its turned corners, kept at the frame's top and left edge.
pub fn rotated_bounds_about(rect: Rect, pivot: (f32, f32), angle: i16) -> Rect {
    if normalized_angle(i32::from(angle)) == 0 {
        return rect;
    }
    let (sin, cos) = (f32::from(angle) / 10.0).to_radians().sin_cos();
    let (x0, y0) = (f32::from(rect.x), f32::from(rect.y));
    let (x1, y1) = (x0 + f32::from(rect.w), y0 + f32::from(rect.h));
    let turned = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| {
        let (dx, dy) = (x - pivot.0, y - pivot.1);
        (pivot.0 + dx * cos - dy * sin, pivot.1 + dx * sin + dy * cos)
    });
    let left = turned.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let top = turned.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
    let right = turned.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
    let bottom = turned.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
    // Finite (from u16 corners); `as` saturates into u16.
    let x = left.floor().max(0.0) as u16;
    let y = top.floor().max(0.0) as u16;
    Rect {
        x,
        y,
        w: (right.ceil() - f32::from(x)).max(1.0) as u16,
        h: (bottom.ceil() - f32::from(y)).max(1.0) as u16,
    }
}

/// The frame rectangle `rect` covers when it is turned by `angle` (tenths of a degree) about its centre: the
/// bounds of the turned box (the box itself when it is not turned), kept at the frame's top and left edge.
pub fn rotated_bounds(rect: Rect, angle: i16) -> Rect {
    if normalized_angle(i32::from(angle)) == 0 {
        return rect;
    }
    let radians = f32::from(angle) / 10.0 * std::f32::consts::PI / 180.0;
    let (sin, cos) = (radians.sin().abs(), radians.cos().abs());
    let (w, h) = (f32::from(rect.w), f32::from(rect.h));
    let (bw, bh) = (w * cos + h * sin, w * sin + h * cos);
    let (cx, cy) = (f32::from(rect.x) + w * 0.5, f32::from(rect.y) + h * 0.5);
    let x0 = (cx - bw * 0.5).floor();
    let y0 = (cy - bh * 0.5).floor();
    let x1 = (cx + bw * 0.5).ceil();
    let y1 = (cy + bh * 0.5).ceil();
    // Finite (from u16 sides); `as` saturates into u16.
    let x = x0.max(0.0) as u16;
    let y = y0.max(0.0) as u16;
    Rect {
        x,
        y,
        w: ((x1 - f32::from(x)).max(1.0)) as u16,
        h: ((y1 - f32::from(y)).max(1.0)) as u16,
    }
}

impl Orientation {
    /// Whether the object is drawn as it is (nothing to save).
    pub fn is_identity(&self) -> bool {
        !self.flip && self.turns.is_multiple_of(4) && normalized_angle(i32::from(self.angle)) == 0
    }

    /// The free turn in radians (clockwise on screen).
    pub fn angle_radians(&self) -> f32 {
        f32::from(self.angle) / 10.0 * std::f32::consts::PI / 180.0
    }

    /// The same orientation with the free turn set to `tenths` of a degree.
    #[must_use]
    pub fn with_angle(self, tenths: i32) -> Self {
        Self {
            angle: normalized_angle(tenths),
            ..self
        }
    }

    /// Whether the object lies on its side (its drawn width is its upright height).
    pub fn swaps_sides(&self) -> bool {
        self.turns % 2 == 1
    }

    /// The orientation after mirroring the drawn object left to right.
    #[must_use]
    pub fn flipped_horizontally(self) -> Self {
        Self {
            flip: !self.flip,
            turns: (4 - self.turns % 4) % 4,
            // A mirror turns the other way.
            angle: normalized_angle(-i32::from(self.angle)),
        }
    }

    /// The orientation after mirroring the drawn object top to bottom (a left-right mirror and half a turn).
    #[must_use]
    pub fn flipped_vertically(self) -> Self {
        Self {
            flip: !self.flip,
            turns: (6 - self.turns % 4) % 4,
            angle: normalized_angle(-i32::from(self.angle)),
        }
    }

    /// The orientation after turning the drawn object `quarter_turns` quarter turns clockwise.
    #[must_use]
    pub fn rotated(self, quarter_turns: u8) -> Self {
        Self {
            flip: self.flip,
            turns: (self.turns % 4 + quarter_turns % 4) % 4,
            angle: self.angle,
        }
    }

    /// The linear part as `[a, b, c, d]`: a point (x, y) relative to the object's centre is drawn at
    /// (a x + c y, b x + d y), in screen coordinates (y down).
    pub fn matrix(&self) -> [f32; 4] {
        let (mut a, mut b, mut c, mut d) = (if self.flip { -1.0 } else { 1.0 }, 0.0, 0.0, 1.0);
        for _ in 0..self.turns % 4 {
            // A quarter turn clockwise on screen takes (x, y) to (-y, x).
            (a, b, c, d) = (-b, a, -d, c);
        }
        if normalized_angle(i32::from(self.angle)) != 0 {
            // Then the free turn: clockwise on screen takes (x, y) to (x cos - y sin, x sin + y cos).
            let (sin, cos) = self.angle_radians().sin_cos();
            (a, b, c, d) = (
                cos * a - sin * b,
                sin * a + cos * b,
                cos * c - sin * d,
                sin * c + cos * d,
            );
        }
        [a, b, c, d]
    }

    /// The pixel of the upright picture shown at pixel (`x`, `y`) of the drawn one, which is `w` x `h`.
    pub fn upright_pixel(&self, x: usize, y: usize, w: usize, h: usize) -> (usize, usize) {
        let (mut x, mut y, mut w, mut h) = (x, y, w, h);
        for _ in 0..self.turns % 4 {
            // Undo one clockwise quarter turn: (x, y) of a w x h picture comes from (y, w - 1 - x) of an h x w one.
            (x, y, w, h) = (y, w.saturating_sub(1).saturating_sub(x), h, w);
        }
        let _ = h;
        if self.flip {
            x = w.saturating_sub(1).saturating_sub(x);
        }
        (x, y)
    }
}

/// Lowest baseline shift (pixels).
pub const MIN_BASELINE: i16 = -100;
/// Highest baseline shift (pixels).
pub const MAX_BASELINE: i16 = 100;

/// Tightest tracking (1/1000 em).
pub const MIN_TRACKING: i16 = -1000;
/// Loosest tracking (1/1000 em).
pub const MAX_TRACKING: i16 = 1000;
/// Encore's 自動 行送り: the lines 120 % of the size apart (measured in Encore CS6: 100 px text, baselines 120 px
/// apart).
pub const AUTO_LEADING: f32 = 1.2;
/// The nearest line pitch (pixels between the baselines).
pub const MIN_LINE_PITCH: u16 = 1;
/// The farthest line pitch.
pub const MAX_LINE_PITCH: u16 = 1000;
/// The line pitches Encore's 行送り list offers, after 自動.
pub const LINE_PITCHES: [u16; 14] = [6, 8, 9, 10, 11, 12, 14, 18, 24, 30, 36, 48, 60, 72];
/// Smallest leading (pixels added to the line height).
pub const MIN_LEADING: i16 = -100;
/// Largest leading (pixels added to the line height).
pub const MAX_LEADING: i16 = 200;

impl TextFormat {
    /// Whether every setting is the default (nothing to save).
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Capitalisation of a text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextCaps {
    /// As typed.
    #[default]
    Normal,
    /// All capitals.
    All,
    /// Small capitals.
    Small,
}

impl TextCaps {
    /// Every choice.
    pub const ALL: [TextCaps; 3] = [TextCaps::Normal, TextCaps::All, TextCaps::Small];

    /// The name in command parameters.
    pub fn as_str(self) -> &'static str {
        match self {
            TextCaps::Normal => "normal",
            TextCaps::All => "all",
            TextCaps::Small => "small",
        }
    }

    /// Parses a command parameter.
    pub fn parse(text: &str) -> Option<TextCaps> {
        Self::ALL.into_iter().find(|caps| caps.as_str() == text)
    }
}

/// Line alignment of a multi-line text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextAlign {
    /// Lines start at the left.
    #[default]
    Left,
    /// Lines are centred.
    Center,
    /// Lines end at the right.
    Right,
    /// A paragraph text's lines reach from one side of its box to the other, the last line of each paragraph
    /// starting at the left (Encore's 均等配置（最終行左揃え）); a text without a box starts at the left.
    Justify,
}

impl TextAlign {
    /// Every choice, in the Character panel's order.
    pub const ALL: [TextAlign; 4] = [
        TextAlign::Left,
        TextAlign::Center,
        TextAlign::Right,
        TextAlign::Justify,
    ];

    /// The name in command parameters.
    pub fn as_str(self) -> &'static str {
        match self {
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
            TextAlign::Justify => "justify",
        }
    }

    /// Parses a command parameter.
    pub fn parse(text: &str) -> Option<TextAlign> {
        Self::ALL.into_iter().find(|align| align.as_str() == text)
    }
}

/// The longest font family name, in characters.
pub const MAX_FONT_NAME_CHARS: usize = 128;

fn default_highlight_group() -> u8 {
    1
}

fn default_true() -> bool {
    true
}

fn is_true(flag: &bool) -> bool {
    *flag
}

fn is_default_highlight_group(group: &u8) -> bool {
    *group == 1
}

/// The colour of an activated button when the menu has no colour set of its own.
pub const DEFAULT_ACTIVATED_COLOR: [u8; 3] = [255, 255, 255];

/// One highlight group of a menu's colour set (Encore's Color Set): the colour over a button while it is selected
/// and while it is activated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HighlightGroup {
    /// While selected (the remote's cursor is on the button).
    pub selected: [u8; 3],
    /// While activated (Enter was pressed).
    pub activated: [u8; 3],
    /// Opacity of the selected colour in per cent (0 to 100; Encore's 不透明度).
    #[serde(default = "full_percent", skip_serializing_if = "is_full_percent")]
    pub selected_opacity: u8,
    /// Opacity of the activated colour in per cent (0 to 100).
    #[serde(default = "full_percent", skip_serializing_if = "is_full_percent")]
    pub activated_opacity: u8,
    /// Encore's "Use Selected Colors as Activated Colors": an activated button looks as it does when selected.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub same_activated: bool,
    /// Colours 2 and 3 (Encore's カラー 2・3: the parts of a subpicture on its `(=2)` / `(=3)` layers); `None` for
    /// tints of colour 1 (half and four fifths of the way to white) at its opacities.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more: Option<[GroupColor; 2]>,
}

/// Colour 2 or 3 of a highlight group (Encore's カラー 2・3): while selected and while activated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupColor {
    /// While selected.
    pub selected: [u8; 3],
    /// Opacity of the selected colour in per cent (0 to 100).
    #[serde(default = "full_percent", skip_serializing_if = "is_full_percent")]
    pub selected_opacity: u8,
    /// While activated.
    pub activated: [u8; 3],
    /// Opacity of the activated colour in per cent (0 to 100).
    #[serde(default = "full_percent", skip_serializing_if = "is_full_percent")]
    pub activated_opacity: u8,
}

/// Colour `n` of a set whose colour 1 is `color`: itself for 1, half way to white for 2 and four fifths of the way
/// for 3 (the colours 2 and 3 of a set made before they existed).
pub fn tint(color: [u8; 3], n: u8) -> [u8; 3] {
    let (part, whole) = match n {
        2 => (1_u16, 2_u16),
        3 => (4, 5),
        _ => return color,
    };
    color.map(|channel| {
        let rest = u16::from(u8::MAX - channel);
        channel.saturating_add(u8::try_from(rest * part / whole).unwrap_or(u8::MAX))
    })
}

/// The opacity of a colour that Encore's automatic colour set makes up for a PSD menu (M6.336).
const AUTOMATIC_TINT_OPACITY: u8 = 47;

/// Colour `n` (2 or 3) that Encore's automatic colour set makes up from `color` when a PSD button has no layer for
/// it (M6.336): halfway to white for 2, thirteen sixteenths of the way for 3 (as Encore's colour set shows them).
fn automatic_tint(color: [u8; 3], n: u8) -> [u8; 3] {
    let (part, whole) = match n {
        2 => (1_u16, 2_u16),
        3 => (13, 16),
        _ => return color,
    };
    color.map(|channel| {
        let rest = u16::from(u8::MAX - channel);
        channel.saturating_add(u8::try_from(rest * part / whole).unwrap_or(u8::MAX))
    })
}

fn full_percent() -> u8 {
    100
}

fn is_full_percent(value: &u8) -> bool {
    *value >= 100
}

impl HighlightGroup {
    /// A group of two fully opaque colours.
    pub fn new(selected: [u8; 3], activated: [u8; 3]) -> Self {
        Self {
            selected,
            activated,
            selected_opacity: 100,
            activated_opacity: 100,
            same_activated: false,
            more: None,
        }
    }

    /// The activated colour and opacity as they are drawn (the selected ones when `same_activated`).
    pub fn activated_look(&self) -> ([u8; 3], u8) {
        self.activated_color(1)
    }

    /// Colour `n` (1 to 3) and its opacity while selected.
    pub fn selected_color(&self, n: u8) -> ([u8; 3], u8) {
        if n <= 1 {
            return (self.selected, self.selected_opacity);
        }
        let more = self.more_colors();
        let color = if n == 2 { more[0] } else { more[1] };
        (color.selected, color.selected_opacity)
    }

    /// Colour `n` (1 to 3) and its opacity while activated, as drawn (the selected ones when `same_activated`).
    pub fn activated_color(&self, n: u8) -> ([u8; 3], u8) {
        if self.same_activated {
            return self.selected_color(n);
        }
        if n <= 1 {
            return (self.activated, self.activated_opacity);
        }
        let more = self.more_colors();
        let color = if n == 2 { more[0] } else { more[1] };
        (color.activated, color.activated_opacity)
    }

    /// Colours 2 and 3: the group's own, or tints of colour 1.
    pub fn more_colors(&self) -> [GroupColor; 2] {
        self.more.unwrap_or_else(|| {
            [2, 3].map(|n| GroupColor {
                selected: tint(self.selected, n),
                selected_opacity: self.selected_opacity,
                activated: tint(self.activated, n),
                activated_opacity: self.activated_opacity,
            })
        })
    }
}

/// Encore's 標準グループ colour: how a button's highlight looks while it is neither selected nor activated. At
/// opacity 0 (the default) it is not seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NormalColor {
    /// The colour.
    pub color: [u8; 3],
    /// Opacity in per cent (0 to 100).
    pub opacity: u8,
}

impl NormalColor {
    /// Whether it is the default (black, not seen).
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Encore's colour set: three highlight groups (every button picks one, `Button::highlight_group`) and the
/// normal colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorSet {
    /// Groups 1 to 3.
    pub groups: [HighlightGroup; 3],
    /// The normal state (Encore's 標準グループ).
    #[serde(default, skip_serializing_if = "NormalColor::is_default")]
    pub normal: NormalColor,
    /// Normal colours 2 and 3 (Encore's 標準グループ 2・3); `None` for [`DEFAULT_NORMAL_MORE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal_more: Option<[NormalColor; 2]>,
}

/// Normal colours 2 and 3 of a set without its own: Encore's dark and mid grey, not seen (opacity 0).
pub const DEFAULT_NORMAL_MORE: [NormalColor; 2] = [
    NormalColor {
        color: [64, 64, 64],
        opacity: 0,
    },
    NormalColor {
        color: [128, 128, 128],
        opacity: 0,
    },
];

impl ColorSet {
    /// Whether every opacity is 0 to 100.
    pub fn is_valid(&self) -> bool {
        self.normal_colors()
            .iter()
            .all(|color| color.opacity <= 100)
            && self.groups.iter().all(|group| {
                group.selected_opacity <= 100
                    && group.activated_opacity <= 100
                    && group.more_colors().iter().all(|color| {
                        color.selected_opacity <= 100 && color.activated_opacity <= 100
                    })
            })
    }

    /// Normal colours 1 to 3.
    pub fn normal_colors(&self) -> [NormalColor; 3] {
        let [second, third] = self.normal_more.unwrap_or(DEFAULT_NORMAL_MORE);
        [self.normal, second, third]
    }

    /// Normal colour `n` (1 to 3).
    pub fn normal_color(&self, n: u8) -> NormalColor {
        let [first, second, third] = self.normal_colors();
        match n {
            2 => second,
            3 => third,
            _ => first,
        }
    }
}

/// An opacity in per cent (0 to 100) as a DVD contrast (0 to 15).
pub fn opacity_to_contrast(opacity: u8) -> u8 {
    u8::try_from((u16::from(opacity.min(100)) * 15 + 50) / 100).unwrap_or(15)
}

/// An opacity in per cent (0 to 100) as an 8-bit alpha (0 to 255).
pub fn opacity_to_alpha(opacity: u8) -> u8 {
    u8::try_from((u16::from(opacity.min(100)) * 255 + 50) / 100).unwrap_or(255)
}

impl Menu {
    /// Removes text `index` (none when there is no such text). The first frame of a threaded text (M6.766) holds
    /// its whole text: the frame after it takes it over, so the text flows from there.
    pub fn remove_text(&mut self, index: usize) -> Option<MenuText> {
        if index >= self.texts.len() {
            return None;
        }
        let removed = self.texts.remove(index);
        if let Some(thread) = removed.thread.filter(|thread| thread.part == 0) {
            let next = self
                .texts
                .iter_mut()
                .filter(|text| text.thread.is_some_and(|other| other.id == thread.id))
                .min_by_key(|text| text.thread.map_or(u16::MAX, |other| other.part));
            if let Some(next) = next {
                next.text.clone_from(&removed.text);
                next.spans.clone_from(&removed.spans);
                next.thread = Some(TextThread {
                    part: 0,
                    from: 0,
                    ..thread
                });
            }
        }
        Some(removed)
    }

    /// How long the menu is shown before its end action: a still menu's duration, or a motion menu's length plus
    /// its later plays (from the loop point). `None` when it stays (no end action, a still menu without a duration,
    /// or a motion menu that loops forever).
    pub fn hold_seconds(&self) -> Option<u32> {
        if self.end_action == Link::NotSet {
            return None;
        }
        match self.motion_seconds() {
            Some(seconds) => {
                let later = self
                    .effective_loop_point()
                    .map_or(f64::from(seconds), |point| {
                        f64::from(seconds) - point.seconds()
                    });
                let total = match self.effective_loops() {
                    MenuLoops::Once => f64::from(seconds),
                    MenuLoops::Times(times) => {
                        f64::from(seconds) + later * f64::from(times.saturating_sub(1))
                    }
                    MenuLoops::Forever => return None,
                };
                // Whole seconds, rounded up; well inside u32.
                Some(total.ceil().clamp(1.0, f64::from(u32::MAX)) as u32)
            }
            None => self.duration_seconds,
        }
    }

    /// Whether the menu's motion buttons play (Encore's モーションボタン with at least one video thumbnail button):
    /// the menu is a motion menu then.
    pub fn plays_buttons(&self) -> bool {
        self.animate_buttons && self.buttons.iter().any(|button| button.thumbnail.is_some())
    }

    /// Whether the menu moves on a disc (a motion menu): a video background, menu audio (a still picture with sound
    /// loops like a motion menu) or motion buttons.
    pub fn is_motion(&self) -> bool {
        matches!(self.background, MenuBackground::Video { .. })
            || self.audio.is_some()
            || self.plays_buttons()
    }

    /// The length of a menu whose motion buttons play over a still background: its duration, 15 seconds by default.
    pub fn motion_buttons_seconds(&self) -> u32 {
        self.duration_seconds.unwrap_or(MOTION_BUTTONS_SECONDS)
    }

    /// The length of one play of a motion menu, when the project knows it: its video background's, over a still
    /// background with audio the menu's duration, or for motion buttons over a still background without audio,
    /// [`Self::motion_buttons_seconds`]. (Without a duration its audio sets the length of a menu; the build measures
    /// it.)
    pub fn motion_seconds(&self) -> Option<u32> {
        match self.background {
            MenuBackground::Video { seconds, .. } => Some(seconds),
            _ if self.audio.is_some() => self.duration_seconds,
            _ if self.plays_buttons() => Some(self.motion_buttons_seconds()),
            _ => None,
        }
    }

    /// The loop point of a motion menu, when it falls inside the motion (Encore's ループポイント).
    pub fn effective_loop_point(&self) -> Option<crate::Tick> {
        let seconds = self.motion_seconds()?;
        self.loop_point
            .filter(|point| point.0 > 0 && point.seconds() < f64::from(seconds))
    }

    /// How many times the motion menu plays: its own setting, or once with an end action and forever without.
    pub fn effective_loops(&self) -> MenuLoops {
        match self.loops {
            Some(MenuLoops::Times(n)) if n <= 1 => MenuLoops::Once,
            Some(loops) => loops,
            None if self.end_action == Link::NotSet => MenuLoops::Forever,
            None => MenuLoops::Once,
        }
    }

    /// The menu's colour set: its own, or the automatic one: the highlight colour (selected) and white (activated)
    /// for all three groups, except that a PSD menu's groups 1 and 2 are in the colours of its buttons' subpicture
    /// layers, selected and activated, fully opaque (Encore's 自動). A colour without a layer is Encore's: a tint of
    /// the group's own colours (group 1 yellow when selected and red when activated, group 2 magenta and blue) at
    /// 47 % (M6.336).
    pub fn color_set_or_default(&self) -> ColorSet {
        self.color_set.unwrap_or_else(|| {
            let mut groups =
                [HighlightGroup::new(self.highlight_color, DEFAULT_ACTIVATED_COLOR); 3];
            for (index, (colors, (selected_base, activated_base))) in [
                (self.subpicture_colors, ([255, 255, 0], [255, 0, 0])),
                (self.second_subpicture_colors, ([255, 0, 255], [0, 0, 255])),
            ]
            .into_iter()
            .enumerate()
            {
                let Some(slot) = groups.get_mut(index).filter(|_| !no_colors(&colors)) else {
                    continue;
                };
                let [first, second, third] = colors;
                let base = *slot;
                let mut group = HighlightGroup::new(
                    first.unwrap_or(base.selected),
                    first.unwrap_or(base.activated),
                );
                group.more = Some([(2, second), (3, third)].map(|(n, own)| match own {
                    Some(own) => GroupColor {
                        selected: own,
                        selected_opacity: 100,
                        activated: own,
                        activated_opacity: 100,
                    },
                    None => GroupColor {
                        selected: automatic_tint(selected_base, n),
                        selected_opacity: AUTOMATIC_TINT_OPACITY,
                        activated: automatic_tint(activated_base, n),
                        activated_opacity: AUTOMATIC_TINT_OPACITY,
                    },
                }));
                *slot = group;
            }
            ColorSet {
                groups,
                normal: NormalColor::default(),
                normal_more: None,
            }
        })
    }

    /// The name of what `link` leads to (Encore's "Set Name from Link"): a timeline, a chapter of one, a menu, a
    /// slideshow or a playlist. `None` for links without a named target.
    pub fn link_target_name(project: &Project, link: &Link) -> Option<String> {
        match link {
            Link::Timeline { id, chapter } => {
                let timeline = project.timelines.get(id)?;
                if *chapter == 0 {
                    return Some(timeline.name.clone());
                }
                let index = usize::try_from(*chapter).ok()?;
                let point = timeline.chapters.get(index)?;
                // A chapter without a name of its own: "Chapter N" in the display language (M6.433).
                Some(project.words.chapter_name(&point.name, index))
            }
            Link::Menu { id, .. } => project.menus.get(id).map(|menu| menu.name.clone()),
            Link::Slideshow { id } => project.slideshows.get(id).map(|show| show.name.clone()),
            Link::Playlist { id } => project.playlists.get(id).map(|list| list.name.clone()),
            Link::ChapterPlaylist { id } => project
                .chapter_playlists
                .get(id)
                .map(|list| list.name.clone()),
            Link::NotSet | Link::Stop | Link::LastMenu | Link::Resume => None,
        }
    }

    /// Highlight group `group` (1 to 3; anything else counts as 1).
    pub fn highlight_group(&self, group: u8) -> HighlightGroup {
        let set = self.color_set_or_default();
        let index = usize::from(group.clamp(1, 3).saturating_sub(1));
        set.groups.get(index).copied().unwrap_or(set.groups[0])
    }
}

/// What a button is for (Encore's button 種類). A chapter index marks its chapter buttons and its previous /
/// next page buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ButtonKind {
    /// An ordinary button (標準).
    #[default]
    Normal,
    /// Plays a chapter (チャプター).
    Chapter,
    /// Goes to the next page (次へ).
    Next,
    /// Goes to the previous page (前へ).
    Previous,
    /// Goes back to the main menu (メイン).
    Main,
}

impl ButtonKind {
    /// Every kind, in Encore's order.
    pub const ALL: [ButtonKind; 5] = [
        ButtonKind::Normal,
        ButtonKind::Chapter,
        ButtonKind::Next,
        ButtonKind::Previous,
        ButtonKind::Main,
    ];

    /// The name in command parameters.
    pub fn as_str(self) -> &'static str {
        match self {
            ButtonKind::Normal => "normal",
            ButtonKind::Chapter => "chapter",
            ButtonKind::Next => "next",
            ButtonKind::Previous => "previous",
            ButtonKind::Main => "main",
        }
    }

    /// Parses a command parameter.
    pub fn parse(text: &str) -> Option<ButtonKind> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }

    /// Whether it is an ordinary button (nothing to save).
    pub fn is_normal(&self) -> bool {
        *self == ButtonKind::Normal
    }
}

/// Where an arrow key goes from the last button of a column (up / down) or a row (left / right) when it wraps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WrapMode {
    /// Round to the other end of the same column / row (Encore's 同じ列内で折り返し / 同じ行内で折り返し).
    #[default]
    SameLine,
    /// On to the next column / row (Encore's 次の列に折り返し / 次の行に折り返し); after the last, the first.
    NextLine,
}

impl WrapMode {
    /// The name in command parameters.
    pub fn as_str(self) -> &'static str {
        match self {
            WrapMode::SameLine => "same",
            WrapMode::NextLine => "next",
        }
    }

    /// Parses a command parameter.
    pub fn parse(text: &str) -> Option<WrapMode> {
        [WrapMode::SameLine, WrapMode::NextLine]
            .into_iter()
            .find(|mode| mode.as_str() == text)
    }
}

/// How automatic routing moves between buttons (Encore's Preferences ▸ Menus ▸ Button Routing).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RouteOptions {
    /// Up / down move between buttons (off: they stay on the button).
    pub vertical: bool,
    /// Up from the top / down from the bottom wraps around.
    pub vertical_wrap: bool,
    /// Where up / down wraps to.
    pub vertical_wrap_mode: WrapMode,
    /// Left / right move between buttons.
    pub horizontal: bool,
    /// Left from the left end / right from the right end wraps around.
    pub horizontal_wrap: bool,
    /// Where left / right wraps to.
    pub horizontal_wrap_mode: WrapMode,
    /// Encore's "Exclude Next and Previous Buttons": next / previous buttons stay out of the other buttons'
    /// routing and sit at its two ends.
    pub exclude_next_previous: bool,
}

impl Default for RouteOptions {
    /// Encore's: both ways on, wrapping in the same column / row.
    fn default() -> Self {
        Self {
            vertical: true,
            vertical_wrap: true,
            vertical_wrap_mode: WrapMode::SameLine,
            horizontal: true,
            horizontal_wrap: true,
            horizontal_wrap_mode: WrapMode::SameLine,
            exclude_next_previous: true,
        }
    }
}

impl RouteOptions {
    /// Whether these are the defaults (nothing to save).
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// How new buttons are named (Encore's Preferences ▸ Menus ▸ Button Sync Defaults).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ButtonDefaults {
    /// "Sync Button Text and Name" of a new button.
    pub sync_name: bool,
    /// "Set Name from Link" of a new button.
    pub name_from_link: bool,
}

impl Default for ButtonDefaults {
    fn default() -> Self {
        Self {
            sync_name: true,
            name_from_link: false,
        }
    }
}

impl ButtonDefaults {
    /// Whether these are the defaults (nothing to save).
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The most guides on one menu.
pub const MAX_MENU_GUIDES: usize = 64;

/// The guides Encore CS6's blank menu starts with: the action-safe lines (5% in from each edge) and the title-safe
/// lines (10% in), four each way (1920x1080: x 96 / 192 / 1728 / 1824, y 54 / 108 / 972 / 1026).
pub fn safe_area_guides(frame: (u16, u16)) -> Vec<Guide> {
    let lines = |length: u16| {
        let (action, title) = (length / 20, length / 10);
        [
            action,
            title,
            length.saturating_sub(title),
            length.saturating_sub(action),
        ]
    };
    let across = lines(frame.1).into_iter().map(|position| Guide {
        orientation: GuideOrientation::Horizontal,
        position,
    });
    let down = lines(frame.0).into_iter().map(|position| Guide {
        orientation: GuideOrientation::Vertical,
        position,
    });
    down.chain(across).collect()
}

/// A guide line in the menu viewer (Encore's guides): buttons snap to it while dragged. Guides are kept with the
/// menu and never reach the disc.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Guide {
    /// Which way the line runs.
    pub orientation: GuideOrientation,
    /// Its position in frame pixels: the y of a horizontal guide, the x of a vertical one.
    pub position: u16,
}

/// Which way a [`Guide`] runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GuideOrientation {
    /// Across the picture, at a y.
    Horizontal,
    /// Down the picture, at an x.
    Vertical,
}

fn default_text_size() -> u16 {
    DEFAULT_TEXT_SIZE
}

impl Default for Menu {
    fn default() -> Self {
        Self {
            id: MenuId(0),
            name: String::new(),
            background: MenuBackground::default(),
            text_color: default_text_color(),
            highlight_color: default_highlight_color(),
            buttons: Vec::new(),
            default_button: 0,
            end_action: Link::NotSet,
            override_link: None,
            duration_seconds: None,
            texts: Vec::new(),
            prohibited_ops: Vec::new(),
            label_font: None,
            description: String::new(),
            widescreen: false,
            audio: None,
            guides: Vec::new(),
            graphics: Vec::new(),
            color_set: None,
            auto_route: true,
            button_offset: 0,
            popup: false,
            popup_background: None,
            loops: None,
            loop_point: None,
            animate_buttons: false,
            rich_highlights: false,
            subpicture_colors: [None; 3],
            second_subpicture_colors: [None; 3],
            page_of: None,
            psd_page: None,
        }
    }
}

fn default_text_color() -> [u8; 3] {
    [255, 255, 255]
}

fn no_colors(colors: &[Option<[u8; 3]>; 3]) -> bool {
    colors.iter().all(Option::is_none)
}

fn default_highlight_color() -> [u8; 3] {
    [255, 208, 0]
}

/// Returns the menu frame size for disc settings.
pub fn frame_size(settings: &DiscSettings) -> (u16, u16) {
    // A Blu-ray disc with HD titles has HD menus (Encore's Blu-ray menus are 1920 x 1080).
    if settings.kind == crate::model::DiscKind::BluRay
        && let Some((width, height, _, _)) = settings.bd_video.hd()
    {
        return (
            u16::try_from(width).unwrap_or(1920),
            u16::try_from(height).unwrap_or(1080),
        );
    }
    match settings.standard {
        VideoStandard::Ntsc => (720, 480),
        VideoStandard::Pal => (720, 576),
    }
}

/// Returns an auto-placed button rectangle.
pub fn auto_button_rect(index: usize, settings: &DiscSettings) -> Rect {
    if crate::hd_frame::hd_frame(settings) {
        // The SD layout, in the middle of the HD frame.
        let sd = DiscSettings {
            kind: crate::model::DiscKind::Dvd,
            standard: VideoStandard::Ntsc,
            ..DiscSettings::default()
        };
        return crate::hd_frame::design_rect(settings, auto_button_rect(index, &sd));
    }
    let (_, frame_h) = frame_size(settings);
    let h: u16 = 48;
    let y = auto_button_y(index, frame_h, h);
    Rect {
        x: 160,
        y,
        w: 400,
        h,
    }
}

fn auto_button_y(index: usize, frame_h: u16, h: u16) -> u16 {
    let index = u32::try_from(index).unwrap_or(u32::MAX);
    let desired = 120u32.saturating_add(64u32.saturating_mul(index));
    let max = u32::from(frame_h).saturating_sub(u32::from(h));
    let y = desired.min(max);
    u16::try_from(y).unwrap_or(frame_h.saturating_sub(h))
}

impl Project {
    /// Adds a menu.
    pub fn add_menu(&mut self, name: Option<String>) -> Result<MenuId, ProjectError> {
        let id = MenuId(self.alloc_id()?);
        let name = name.unwrap_or_else(|| self.words.menu(id.0));
        self.menus.insert(
            id,
            Menu {
                id,
                name,
                // A new menu takes the disc's aspect ratio.
                widescreen: self.settings.widescreen,
                ..Default::default()
            },
        );
        Ok(id)
    }

    /// Whether the disc's menus are 16:9: the first menu's choice (a DVD's menus share one aspect ratio).
    pub fn menus_wide(&self) -> bool {
        self.menus
            .values()
            .next()
            .is_some_and(|menu| menu.widescreen)
    }

    /// Borrows a menu.
    pub fn menu(&self, id: MenuId) -> Option<&Menu> {
        self.menus.get(&id)
    }

    /// Mutably borrows a menu.
    pub fn menu_mut(&mut self, id: MenuId) -> Option<&mut Menu> {
        self.menus.get_mut(&id)
    }

    /// Adds a button.
    pub fn add_button(
        &mut self,
        menu: MenuId,
        label: String,
        rect: Option<Rect>,
        link: Link,
    ) -> Result<usize, ProjectError> {
        let index = self
            .menu(menu)
            .ok_or_else(|| ProjectError::Invalid("menu does not exist".to_string()))?
            .buttons
            .len();

        if index >= MAX_BUTTONS {
            return Err(ProjectError::Invalid(
                "menu has too many buttons".to_string(),
            ));
        }

        let rect = rect.unwrap_or_else(|| auto_button_rect(index, &self.settings));
        let defaults = self.settings.button_defaults;
        // Encore と同じく、ボタンの名前はボタンテキスト（空なら番号）。環境設定で「リンク先から名前を設定」なら
        // リンク先の名前。
        let linked = defaults
            .name_from_link
            .then(|| Menu::link_target_name(self, &link))
            .flatten();
        let name = match linked {
            Some(name) => name,
            None if label.trim().is_empty() => self.words.button(index.saturating_add(1)),
            None => label.clone(),
        };

        let menu = self
            .menu_mut(menu)
            .ok_or_else(|| ProjectError::Invalid("menu does not exist".to_string()))?;

        menu.buttons.push(Button {
            effects: Default::default(),
            name,
            label,
            rect,
            link,
            auto_activate: false,
            override_link: None,
            highlight_group: 1,
            sync_name: defaults.sync_name,
            name_from_link: defaults.name_from_link,
            routes: None,
            audio: None,
            subtitle: crate::model::SubtitleDefault::NoChange,
            kind: Default::default(),
            text_subpicture: true,
            transition: None,
            label_format: Default::default(),
            label_font_style: None,
            shadow: None,
            orientation: Default::default(),
            thumbnail: None,
            subpicture: None,
            label_offset: [0, 0],
            thumbnail_offset: [0, 0],
            body: None,
            psd_layer: None,
            hidden: false,
            locked: false,
        });

        Ok(index)
    }

    /// Removes a button.
    pub fn remove_button(&mut self, menu: MenuId, index: usize) -> Result<(), ProjectError> {
        // M6.860: as several at once: the default button, routes and links follow the buttons after it.
        self.remove_buttons(menu, &[index])
    }
}

#[cfg(test)]
mod color_set_tests {
    use super::{
        ColorSet, DEFAULT_NORMAL_MORE, GroupColor, HighlightGroup, NormalColor, opacity_to_alpha,
        opacity_to_contrast, tint,
    };

    #[test]
    fn an_older_colour_set_reads_as_fully_opaque() -> Result<(), serde_json::Error> {
        let group = r#"{"selected": [1, 2, 3], "activated": [4, 5, 6]}"#;
        let text = format!(r#"{{"groups": [{group}, {group}, {group}]}}"#);
        let set: ColorSet = serde_json::from_str(&text)?;
        assert_eq!(set.groups[0], HighlightGroup::new([1, 2, 3], [4, 5, 6]));
        assert_eq!(set.normal, NormalColor::default());
        // Written back, it has no new fields.
        assert_eq!(
            serde_json::to_string(&set.groups[0])?,
            r#"{"selected":[1,2,3],"activated":[4,5,6]}"#
        );
        Ok(())
    }

    #[test]
    fn opacities_become_contrasts_and_alphas() {
        assert_eq!(opacity_to_contrast(0), 0);
        assert_eq!(opacity_to_contrast(47), 7);
        assert_eq!(opacity_to_contrast(100), 15);
        assert_eq!(opacity_to_contrast(250), 15);
        assert_eq!(opacity_to_alpha(47), 120);
        assert_eq!(opacity_to_alpha(100), 255);
    }

    #[test]
    fn the_activated_look_follows_the_check_box() {
        let mut group = HighlightGroup::new([1, 1, 1], [2, 2, 2]);
        group.selected_opacity = 40;
        assert_eq!(group.activated_look(), ([2, 2, 2], 100));
        group.same_activated = true;
        assert_eq!(group.activated_look(), ([1, 1, 1], 40));
    }

    #[test]
    fn a_psd_menus_automatic_set_uses_its_layer_colours() {
        let mut menu = crate::Menu {
            highlight_color: [1, 1, 1],
            ..crate::Menu::default()
        };
        let plain = menu.color_set_or_default();
        assert_eq!(
            plain.groups[0],
            HighlightGroup::new([1, 1, 1], [255, 255, 255])
        );
        menu.subpicture_colors = [Some([255, 255, 0]), None, Some([255, 0, 255])];
        let set = menu.color_set_or_default();
        let group = set.groups[0];
        assert_eq!(group.selected_color(1), ([255, 255, 0], 100));
        assert_eq!(group.activated_color(1), ([255, 255, 0], 100));
        // M6.336: colour 2 has no layer: Encore's tint of group 1's yellow / red at 47 %.
        assert_eq!(group.selected_color(2), ([255, 255, 127], 47));
        assert_eq!(group.activated_color(2), ([255, 127, 127], 47));
        assert_eq!(group.activated_color(3), ([255, 0, 255], 100));
        // Without a second button's colours the other groups stay as they were.
        assert_eq!(set.groups[1], plain.groups[1]);
        // A second button's colours are group 2, its missing colours tints of magenta / blue.
        menu.second_subpicture_colors = [Some([0, 0, 230]), None, None];
        let set = menu.color_set_or_default();
        let second = set.groups[1];
        assert_eq!(second.selected_color(1), ([0, 0, 230], 100));
        assert_eq!(second.selected_color(2), ([255, 127, 255], 47));
        assert_eq!(second.selected_color(3), ([255, 207, 255], 47));
        assert_eq!(second.activated_color(2), ([127, 127, 255], 47));
        assert_eq!(second.activated_color(3), ([207, 207, 255], 47));
        assert_eq!(set.groups[0], group);
        assert_eq!(set.groups[2], plain.groups[2]);
        // A set of the menu's own wins.
        menu.color_set = Some(plain);
        assert_eq!(menu.color_set_or_default(), plain);
    }

    #[test]
    fn colours_two_and_three_are_tints_until_set() -> Result<(), serde_json::Error> {
        assert_eq!(tint([255, 0, 100], 1), [255, 0, 100]);
        assert_eq!(tint([255, 0, 100], 2), [255, 127, 177]);
        assert_eq!(tint([255, 0, 100], 3), [255, 204, 224]);
        let mut group = HighlightGroup::new([0, 0, 0], [255, 0, 0]);
        group.selected_opacity = 47;
        assert_eq!(group.selected_color(2), ([127, 127, 127], 47));
        assert_eq!(group.activated_color(3), ([255, 204, 204], 100));
        let own = GroupColor {
            selected: [1, 2, 3],
            selected_opacity: 10,
            activated: [4, 5, 6],
            activated_opacity: 20,
        };
        group.more = Some([own, own]);
        assert_eq!(group.selected_color(3), ([1, 2, 3], 10));
        assert_eq!(group.activated_color(2), ([4, 5, 6], 20));
        group.same_activated = true;
        assert_eq!(group.activated_color(2), ([1, 2, 3], 10));
        // Written and read back.
        let text = serde_json::to_string(&group)?;
        assert_eq!(serde_json::from_str::<HighlightGroup>(&text)?, group);

        let mut set = ColorSet {
            groups: [group; 3],
            normal: NormalColor::default(),
            normal_more: None,
        };
        assert_eq!(set.normal_color(2), DEFAULT_NORMAL_MORE[0]);
        assert!(set.is_valid());
        set.normal_more = Some([
            NormalColor {
                color: [9, 9, 9],
                opacity: 30,
            },
            NormalColor {
                color: [9, 9, 9],
                opacity: 101,
            },
        ]);
        assert_eq!(set.normal_color(2).opacity, 30);
        assert!(!set.is_valid());
        Ok(())
    }
}

#[cfg(test)]
mod orientation_tests {
    use super::Orientation;

    /// Where the corners of a 3 x 2 picture land, by the matrix (relative to the centre, doubled to stay whole).
    fn corners(o: Orientation) -> Vec<(i32, i32)> {
        let [a, b, c, d] = o.matrix();
        [(-3.0f32, -2.0f32), (3.0, -2.0), (3.0, 2.0), (-3.0, 2.0)]
            .iter()
            .map(|(x, y)| ((a * x + c * y) as i32, (b * x + d * y) as i32))
            .collect()
    }

    #[test]
    fn mirrors_and_turns_compose() {
        let id = Orientation::default();
        assert!(
            id.flipped_horizontally()
                .flipped_horizontally()
                .is_identity()
        );
        assert!(id.flipped_vertically().flipped_vertically().is_identity());
        assert!(id.rotated(1).rotated(3).is_identity());
        assert_eq!(
            id.flipped_horizontally().flipped_vertically(),
            id.rotated(2)
        );
        // A left-right mirror of a turned object mirrors what is drawn, not the upright picture.
        let turned = id.rotated(1).flipped_horizontally();
        assert_eq!(corners(turned), {
            let drawn = corners(id.rotated(1));
            drawn.iter().map(|(x, y)| (-x, *y)).collect::<Vec<_>>()
        });
        let turned = id.rotated(1).flipped_vertically();
        assert_eq!(corners(turned), {
            let drawn = corners(id.rotated(1));
            drawn.iter().map(|(x, y)| (*x, -y)).collect::<Vec<_>>()
        });
    }

    #[test]
    fn a_quarter_turn_moves_the_top_left_to_the_top_right() {
        let quarter = Orientation::default().rotated(1);
        assert_eq!(corners(quarter)[0], (2, -3));
        // The drawn picture is 2 x 3; its top-right pixel shows the upright top-left one.
        assert_eq!(quarter.upright_pixel(1, 0, 2, 3), (0, 0));
        assert_eq!(quarter.upright_pixel(0, 0, 2, 3), (0, 1));
        let mirrored = Orientation {
            flip: true,
            turns: 0,
            angle: 0,
        };
        assert_eq!(mirrored.upright_pixel(0, 0, 3, 2), (2, 0));
    }

    /// M6.191: the free turn (tenths of a degree) wraps into -179.9..180, turns the matrix clockwise on screen, is
    /// mirrored by a flip, kept by quarter turns, and makes the turned box's bounds.
    #[test]
    fn a_free_turn_turns_the_matrix_and_the_bounds() {
        use super::{normalized_angle, rotated_bounds};
        assert_eq!(normalized_angle(3600 + 300), 300);
        assert_eq!(normalized_angle(-1900), 1700);
        assert_eq!(normalized_angle(1800), 1800);
        let turned = Orientation::default().with_angle(900);
        // A quarter by the free turn draws (1, 0) at (0, 1), as a quarter turn does.
        let [a, b, c, d] = turned.matrix();
        assert!(
            a.abs() < 1e-5 && (b - 1.0).abs() < 1e-5 && (c + 1.0).abs() < 1e-5 && d.abs() < 1e-5
        );
        assert!(!turned.is_identity());
        assert_eq!(turned.flipped_horizontally().angle, -900);
        assert_eq!(turned.rotated(1).angle, 900);
        assert!(Orientation::default().with_angle(3600).is_identity());
        let rect = super::Rect {
            x: 100,
            y: 100,
            w: 200,
            h: 100,
        };
        assert_eq!(rotated_bounds(rect, 0), rect);
        // On its side about the centre (200, 150): 100 wide, 200 high.
        assert_eq!(
            rotated_bounds(rect, 900),
            super::Rect {
                x: 150,
                y: 50,
                w: 100,
                h: 200
            }
        );
        let diagonal = rotated_bounds(rect, 450);
        // 300 / √2 ≈ 212.1 each way.
        assert!(
            (212..=214).contains(&diagonal.w) && (212..=214).contains(&diagonal.h),
            "{diagonal:?}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Button, ContentBox, MAX_BUTTONS, MAX_RECT_SIDE, Rect, auto_button_rect, frame_size,
    };
    use crate::ids::MenuId;
    use crate::link::Link;
    use crate::model::{DiscSettings, Project, VideoStandard};
    use std::error::Error;

    /// M6.995: the sides a damaged project gives a button are read in reason, and what it says is kept otherwise.
    #[test]
    fn a_side_no_frame_has_is_read_in_reason() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let menu = project.add_menu(None)?;
        project.add_button(menu, "Play".to_string(), None, Link::Stop)?;
        let button = project.menu(menu).and_then(|menu| menu.buttons.first());
        let mut value = serde_json::to_value(button.ok_or("button")?)?;
        value["rect"] = serde_json::json!({"x": 7, "y": 8, "w": 65_535, "h": 1_080});
        value["body"] = serde_json::json!({"x": -7, "y": 8, "w": 1_920, "h": 32_767});
        let read: Button = serde_json::from_value(value)?;
        assert_eq!(
            read.rect,
            Rect {
                x: 7,
                y: 8,
                w: MAX_RECT_SIDE,
                h: 1_080
            }
        );
        assert_eq!(
            read.body,
            Some(ContentBox {
                x: -7,
                y: 8,
                w: 1_920,
                h: MAX_RECT_SIDE
            })
        );
        Ok(())
    }

    #[test]
    fn add_menu_and_buttons() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let menu = project.add_menu(None)?;
        assert_eq!(menu, MenuId(1));
        assert_eq!(project.menu(menu).ok_or("missing menu")?.name, "Menu 1");

        let first = project.add_button(menu, "Play".to_string(), None, Link::Stop)?;
        let second = project.add_button(menu, "Quit".to_string(), None, Link::NotSet)?;
        assert_eq!(first, 0);
        assert_eq!(second, 1);

        let menu = project.menu(menu).ok_or("missing menu")?;
        let y_values: Vec<u16> = menu.buttons.iter().map(|button| button.rect.y).collect();
        assert_eq!(y_values, vec![120, 184]);
        // Encore と同じく、名前はボタンテキスト（空なら番号）。
        assert_eq!(menu.buttons.first().ok_or("missing button")?.name, "Play");

        Ok(())
    }

    /// M6.899: a still menu with audio plays for its duration, and without one for the audio's length (which the build
    /// measures).
    #[test]
    fn a_duration_goes_before_the_audios_length() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let id = project.add_menu(None)?;
        let menu = project.menu_mut(id).ok_or("menu")?;
        menu.audio = Some(crate::AssetId(1));
        menu.end_action = crate::Link::Stop;
        assert_eq!((menu.motion_seconds(), menu.hold_seconds()), (None, None));
        menu.duration_seconds = Some(8);
        assert_eq!(menu.motion_seconds(), Some(8));
        assert_eq!(menu.hold_seconds(), Some(8));
        menu.loops = Some(crate::MenuLoops::Times(3));
        assert_eq!(menu.hold_seconds(), Some(24));
        Ok(())
    }

    #[test]
    fn remove_button_fixes_default_button() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let menu = project.add_menu(Some("Main".to_string()))?;
        project.add_button(menu, "A".to_string(), None, Link::Stop)?;
        project.add_button(menu, "B".to_string(), None, Link::Stop)?;

        project.menu_mut(menu).ok_or("missing menu")?.default_button = 1;
        project.remove_button(menu, 1)?;

        let menu = project.menu(menu).ok_or("missing menu")?;
        assert_eq!(menu.default_button, 0);

        Ok(())
    }

    #[test]
    fn max_buttons() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let menu = project.add_menu(None)?;

        for index in 0..MAX_BUTTONS {
            project.add_button(menu, format!("Button {index}"), None, Link::Stop)?;
        }

        assert!(
            project
                .add_button(menu, "One too many".to_string(), None, Link::Stop)
                .is_err()
        );

        Ok(())
    }

    #[test]
    fn frame_and_auto_rect() {
        let mut settings = DiscSettings::default();
        assert_eq!(frame_size(&settings), (720, 480));

        let rect = auto_button_rect(0, &settings);
        assert_eq!(
            rect,
            Rect {
                x: 160,
                y: 120,
                w: 400,
                h: 48
            }
        );

        settings.standard = VideoStandard::Pal;
        assert_eq!(frame_size(&settings), (720, 576));

        let rect = auto_button_rect(100, &settings);
        assert_eq!(rect.y, 528);
    }
}
