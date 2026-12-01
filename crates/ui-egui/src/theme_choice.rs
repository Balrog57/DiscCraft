//! The interface's theme as the Craft apps choose it (M9.81): the appearance (follow the system, dark or light) and a
//! theme for each, shared with the other Craft apps through the suite's selection (craft-theme-store, the folder
//! `ArtCraft/themes`). DiscCraft's own palette (Encore's, [`ENCORE`]) is one of the themes and the default; with it
//! the screen draws exactly as before. Another theme's colours (a built-in Craft theme or one in the suite's
//! library) are resolved with craft-theme and handed to [`crate::theme`], whose colours then take them by their
//! roles, and to the UI runtime (its dock and menus).
//!
//! The preferences and the suite agree as PhotoCraft's do: at the start, once the suite's selection is read, the
//! suite's chosen fields win and DiscCraft's own fill the rest (and go to the suite); a change in Preferences goes to
//! the suite; a change another app made comes back into the preferences.

use std::sync::{Arc, RwLock};

use craft_theme::{Mode, ModeChoice, SuiteChoice, ThemeDef, ThemeId};
use craft_theme_store::{SelectionChange, SuiteClient};
use serde::{Deserialize, Serialize};

/// DiscCraft's own palette (Encore's colours), as a theme of the suite.
pub(crate) const ENCORE: &str = "disccraft.encore";

/// Light, dark or as the system says (Preferences ▸ Interface ▸ Appearance).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ModeSetting {
    /// The system's light or dark.
    System,
    /// The dark look (Encore's).
    #[default]
    Dark,
    /// The light look.
    Light,
}

impl ModeSetting {
    /// The choices, in the order Preferences lists them.
    pub(crate) const ALL: [ModeSetting; 3] =
        [ModeSetting::System, ModeSetting::Dark, ModeSetting::Light];

    /// The name Preferences shows.
    pub(crate) fn label(self) -> &'static str {
        match self {
            ModeSetting::System => crate::i18n::tl!("System"),
            ModeSetting::Dark => crate::i18n::tl!("Dark"),
            ModeSetting::Light => crate::i18n::tl!("Light"),
        }
    }

    fn choice(self) -> ModeChoice {
        match self {
            ModeSetting::System => ModeChoice::System,
            ModeSetting::Dark => ModeChoice::Dark,
            ModeSetting::Light => ModeChoice::Light,
        }
    }

    fn from_choice(choice: ModeChoice) -> Self {
        match choice {
            ModeChoice::System => ModeSetting::System,
            ModeChoice::Dark => ModeSetting::Dark,
            ModeChoice::Light => ModeSetting::Light,
        }
    }
}

/// The interface's theme choice, kept in `config.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ThemeChoice {
    /// Light, dark or the system's.
    pub(crate) mode: ModeSetting,
    /// The theme of the dark look.
    pub(crate) dark: String,
    /// The theme of the light look.
    pub(crate) light: String,
}

impl Default for ThemeChoice {
    fn default() -> Self {
        Self {
            mode: ModeSetting::Dark,
            dark: ENCORE.to_owned(),
            light: ENCORE.to_owned(),
        }
    }
}

impl ThemeChoice {
    /// The choice the suite shows, over `self` for the fields it has not chosen.
    fn with_suite(&self, suite: &SuiteChoice) -> ThemeChoice {
        ThemeChoice {
            mode: suite.mode.map_or(self.mode, ModeSetting::from_choice),
            dark: suite
                .theme_dark
                .as_ref()
                .map_or_else(|| self.dark.clone(), |id| id.as_str().to_owned()),
            light: suite
                .theme_light
                .as_ref()
                .map_or_else(|| self.light.clone(), |id| id.as_str().to_owned()),
        }
    }

    /// What changed from `before`, as a change of the suite's selection.
    fn change_from(&self, before: &ThemeChoice) -> SelectionChange {
        let mut change = SelectionChange::default();
        if self.mode != before.mode {
            change.mode = Some(self.mode.choice());
        }
        if self.dark != before.dark {
            change.theme_dark = ThemeId::parse(&self.dark).ok();
        }
        if self.light != before.light {
            change.theme_light = ThemeId::parse(&self.light).ok();
        }
        change
    }
}

/// The theme the screen shows now, for the UI runtime's root ([`crate::framework`]): its id, and its definition
/// when the runtime does not have it built in (DiscCraft's palette, a library theme).
static SHOWN: RwLock<Option<(ThemeId, Option<Arc<ThemeDef>>)>> = RwLock::new(None);

/// The theme the runtime shows (see [`SHOWN`]); `None` before the first frame.
pub(crate) fn shown() -> Option<(ThemeId, Option<Arc<ThemeDef>>)> {
    SHOWN.read().ok().and_then(|shown| shown.clone())
}

/// The interface's themes: the choice, the suite it is shared with, and what is on screen.
pub(crate) struct Themes {
    suite: SuiteClient,
    choice: ThemeChoice,
    /// The choice the preferences and the suite last agreed on.
    agreed: Option<ThemeChoice>,
    /// Whether the suite's selection was read and merged once.
    started: bool,
    /// The theme and mode on screen, so that a frame only resolves again when they change.
    showing: Option<(String, bool, u64)>,
}

impl Themes {
    /// The themes with `choice`, the suite in memory (a test's, a capture's): nothing is shared.
    pub(crate) fn memory(choice: ThemeChoice) -> Self {
        Self {
            suite: SuiteClient::memory(),
            choice,
            agreed: None,
            started: false,
            showing: None,
        }
    }

    /// The themes with `choice`, sharing the suite's folder with the other Craft apps (in memory while the
    /// manual's capture script plays, so that its pictures do not depend on this computer's choice).
    pub(crate) fn open(ctx: &egui::Context, choice: ThemeChoice) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        if std::env::var_os("DISCCRAFT_CAPTURE").is_none() {
            use craft_theme_store::{StoreOptions, SuiteDir, SuiteWatch};
            let ctx = ctx.clone();
            let options = StoreOptions::new(concat!("disccraft ", env!("CARGO_PKG_VERSION")));
            let watch = SuiteWatch::open(&SuiteDir::resolve(false), options, move || {
                ctx.request_repaint();
            });
            return Self {
                suite: SuiteClient::new(watch),
                ..Self::memory(choice)
            };
        }
        let _ = ctx;
        Self::memory(choice)
    }

    /// The choice Preferences shows.
    pub(crate) fn choice(&self) -> &ThemeChoice {
        &self.choice
    }

    /// Preferences chose `choice`: kept, and sent to the suite.
    pub(crate) fn choose(&mut self, choice: ThemeChoice) {
        if let Some(agreed) = &self.agreed {
            let change = choice.change_from(agreed);
            if !change.is_empty() {
                self.suite.change(change);
            }
            self.agreed = Some(choice.clone());
        }
        self.choice = choice;
    }

    /// Brings the choice and the suite together (see the module): `true` when the choice changed because of the
    /// suite (to be saved).
    pub(crate) fn sync(&mut self) -> bool {
        let moved = self.suite.sync();
        if !self.suite.selection_read() {
            return false;
        }
        if !self.started {
            self.started = true;
            let chosen = self.suite.accepted().suite.clone();
            let start = self.choice.with_suite(&chosen);
            // DiscCraft's own choice fills what the suite has not chosen.
            let mut fill = SelectionChange::default();
            if chosen.mode.is_none() && self.choice.mode != ModeSetting::default() {
                fill.mode = Some(self.choice.mode.choice());
            }
            if chosen.theme_dark.is_none() && self.choice.dark != ENCORE {
                fill.theme_dark = ThemeId::parse(&self.choice.dark).ok();
            }
            if chosen.theme_light.is_none() && self.choice.light != ENCORE {
                fill.theme_light = ThemeId::parse(&self.choice.light).ok();
            }
            if !fill.is_empty() {
                self.suite.change(fill);
            }
            let changed = start != self.choice;
            self.choice = start.clone();
            self.agreed = Some(start);
            return changed;
        }
        if !moved {
            return false;
        }
        let Some(agreed) = self.agreed.clone() else {
            return false;
        };
        let suite = agreed.with_suite(&self.suite.shown());
        if suite == agreed {
            return false;
        }
        self.choice = suite.clone();
        self.agreed = Some(suite);
        true
    }

    /// The themes Preferences lists for the dark (or light) look: DiscCraft's palette first, then the suite's
    /// built-in themes and its library that have that look, each with its name.
    pub(crate) fn options(&self, dark: bool) -> Vec<(String, String)> {
        let mode = if dark { Mode::Dark } else { Mode::Light };
        let mut options = vec![(
            ENCORE.to_owned(),
            crate::i18n::tl!("DiscCraft (Encore)").to_owned(),
        )];
        let library = self.suite.snapshot().index.clone();
        let themes = craft_theme::builtins()
            .iter()
            .chain(library.iter().map(|entry| &entry.theme));
        for theme in themes {
            if theme.variants.mode_for(mode) == mode
                && !options.iter().any(|(id, _)| id == theme.id.as_str())
            {
                options.push((theme.id.as_str().to_owned(), theme.name.clone()));
            }
        }
        options
    }

    /// Before each frame: the look the choice resolves to on `ctx` (the system's for **Match System**), and its
    /// theme's colours handed to [`crate::theme`] and the runtime when they changed.
    pub(crate) fn apply(&mut self, ctx: &egui::Context) {
        let dark = match self.choice.mode {
            ModeSetting::Dark => true,
            ModeSetting::Light => false,
            ModeSetting::System => ctx.system_theme() != Some(egui::Theme::Light),
        };
        let id = if dark {
            &self.choice.dark
        } else {
            &self.choice.light
        };
        let revision = self.suite.snapshot().accepted.library_revision;
        let wanted = (id.clone(), dark, revision);
        if self.showing.as_ref() == Some(&wanted) {
            return;
        }
        crate::theme::set_light(ctx, !dark);
        let def = (id != ENCORE)
            .then(|| ThemeId::parse(id).ok())
            .flatten()
            .and_then(|theme| {
                craft_theme::builtins()
                    .iter()
                    .find(|def| def.id == theme)
                    .cloned()
                    .or_else(|| self.suite.theme(&theme))
            });
        let shown = match def {
            Some(def) => {
                let mode = if dark { Mode::Dark } else { Mode::Light };
                let appearance = craft_ui::runtime::env::RootEnv::new()
                    .mode(mode)
                    .appearance(ctx);
                let resolved = craft_theme::resolve(&def, appearance, None);
                crate::theme::set_themed(Some(resolved.tokens.color));
                let builtin = craft_theme::builtins().iter().any(|b| b.id == def.id);
                let id = def.id.clone();
                Some((id, (!builtin).then(|| Arc::new(def))))
            }
            // DiscCraft's palette (and a theme the suite cannot give: it shows DiscCraft's), which the runtime takes
            // from DiscCraft's own theme file.
            None => {
                crate::theme::set_themed(None);
                None
            }
        };
        crate::theme::restyle(ctx);
        if let Ok(mut slot) = SHOWN.write() {
            *slot = shown;
        }
        self.showing = Some(wanted);
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{ENCORE, ModeSetting, ThemeChoice, Themes};

    #[test]
    fn the_default_is_disccrafts_palette_in_the_dark_look() {
        let choice = ThemeChoice::default();
        assert_eq!(choice.mode, ModeSetting::Dark);
        assert_eq!(
            (choice.dark.as_str(), choice.light.as_str()),
            (ENCORE, ENCORE)
        );
    }

    #[test]
    fn preferences_list_disccraft_first_then_the_suites_themes_for_the_look() {
        let themes = Themes::memory(ThemeChoice::default());
        for dark in [true, false] {
            let options = themes.options(dark);
            assert_eq!(options.first().map(|(id, _)| id.as_str()), Some(ENCORE));
            assert!(
                options.len() > 1,
                "the suite's built-in themes are listed too"
            );
            let mode = if dark {
                craft_theme::Mode::Dark
            } else {
                craft_theme::Mode::Light
            };
            for (id, _) in options.iter().skip(1) {
                let def = craft_theme::builtins()
                    .iter()
                    .find(|def| def.id.as_str() == id)
                    .expect("a built-in");
                assert_eq!(def.variants.mode_for(mode), mode, "{id}");
            }
        }
    }

    #[test]
    fn a_change_to_the_suite_names_only_what_changed() {
        let before = ThemeChoice::default();
        let mut after = before.clone();
        after.mode = ModeSetting::Light;
        let change = after.change_from(&before);
        assert_eq!(change.mode, Some(craft_theme::ModeChoice::Light));
        assert!(change.theme_dark.is_none() && change.theme_light.is_none());
    }

    #[test]
    fn another_theme_gives_its_colours_and_disccrafts_gives_back_encores() {
        let ctx = egui::Context::default();
        let built_in = craft_theme::builtins()
            .iter()
            .find(|def| def.variants.mode_for(craft_theme::Mode::Dark) == craft_theme::Mode::Dark)
            .expect("a dark built-in");
        let mut themes = Themes::memory(ThemeChoice {
            mode: ModeSetting::Dark,
            dark: built_in.id.as_str().to_owned(),
            light: ENCORE.to_owned(),
        });
        themes.apply(&ctx);
        let panel = crate::theme::PANEL.get();
        let token = built_in_panel(built_in, &ctx);
        assert_eq!(panel, token);
        themes.choose(ThemeChoice::default());
        themes.apply(&ctx);
        assert_eq!(crate::theme::PANEL.get(), crate::theme::PANEL.pick(false));
        crate::theme::set_themed(None);
    }

    fn built_in_panel(def: &craft_theme::ThemeDef, ctx: &egui::Context) -> egui::Color32 {
        let appearance = craft_ui::runtime::env::RootEnv::new()
            .mode(craft_theme::Mode::Dark)
            .appearance(ctx);
        let craft_theme::Rgba([r, g, b, a]) = craft_theme::resolve(def, appearance, None)
            .tokens
            .color
            .get(craft_theme::ColorToken::SurfacePanel);
        crate::theme::rgba_unmultiplied(r, g, b, a)
    }
}
