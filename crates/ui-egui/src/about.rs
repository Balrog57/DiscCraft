//! ヘルプ ▸ DiscCraft について…（Encore の「Adobe Encore について…」にあたる）。

use crate::app::DiscCraftApp;
use crate::i18n::{tl, tlf};
use crate::widgets::CraftWidgets as _;

use craft_ui::sections::DialogRole;

impl DiscCraftApp {
    /// 「DiscCraft について」ダイアログ（開いているときだけ描く）。
    pub(crate) fn about_window(&mut self, ui: &mut egui::Ui) {
        if !self.about_open {
            return;
        }
        let answer = crate::widgets::dialog("about_disccraft", tl!("About DiscCraft"))
            .button(tl!("OK"), DialogRole::Accept)
            .show(ui, |ui| {
                ui.set_width(360.0);
                ui.label(egui::RichText::new("DiscCraft").heading());
                ui.label(tlf!(
                    "Version {version}",
                    version = crate::help::version_text()
                ));
                ui.add_space(crate::theme::GAP);
                ui.label(tl!("DVD and Blu-ray authoring."));
                ui.label(tlf!(
                    "License: {license}",
                    license = env!("CARGO_PKG_LICENSE")
                ));
                ui.add_space(crate::theme::GAP);
                // The community and the project, as FilmCraft's About shows them.
                let _ = ui.web_link(tl!("Join the ArtCraft Discord"), crate::help::DISCORD);
                let _ = ui.web_link("getartcraft.com", crate::help::WEBSITE);
                let _ = ui.web_link(tl!("DiscCraft on GitHub"), crate::help::GITHUB);
            });
        if answer.accepted().is_some() {
            self.about_open = false;
        }
    }
}
