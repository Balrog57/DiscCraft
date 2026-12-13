//! Encore's menu pages (メニュー ▸ 新規ページを追加): a menu can have later pages, each an empty menu of its own
//! with the first page's look and settings. A page is a menu of the project (the build makes one menu PGC per
//! page, and links reach a page like any menu); [`crate::Menu::page_of`] ties it to its first page, which is the
//! one the project lists show.

use crate::ids::MenuId;
use crate::io::ProjectError;
use crate::menu::Menu;
use crate::model::Project;

impl Project {
    /// The first page of `menu`: itself, unless it is a later page.
    pub fn menu_root(&self, menu: MenuId) -> MenuId {
        self.menu(menu)
            .and_then(|found| found.page_of)
            .filter(|root| self.menus.contains_key(root))
            .unwrap_or(menu)
    }

    /// Whether `menu` is a later page of another menu (the lists show only first pages).
    pub fn is_menu_page(&self, menu: MenuId) -> bool {
        self.menu_root(menu) != menu
    }

    /// The pop-up menu the remote's Pop-up Menu key opens over `timeline` on a Blu-ray disc (M6.579): its "Set
    /// Pop-up Menu", else (as before) its remote menu when that is a pop-up menu. Only a menu set as a Blu-ray pop-up
    /// menu that has buttons pops up.
    pub fn timeline_popup(&self, timeline: &crate::Timeline) -> Option<MenuId> {
        // Its own names the pop-up by any page (the first page is meant); the remote menu names the page it shows.
        let id = match (&timeline.popup_menu, &timeline.menu_remote) {
            (crate::Link::Menu { id, .. }, _) => self.menu_root(*id),
            (crate::Link::NotSet, crate::Link::Menu { id, .. }) => *id,
            _ => return None,
        };
        let has_buttons = self.menu_pages(id).iter().any(|page| {
            self.menu(*page)
                .is_some_and(|menu| !menu.buttons.is_empty())
        });
        self.menus
            .get(&id)
            .filter(|menu| menu.popup && has_buttons)
            .map(|_| id)
    }

    /// The pages of the menu `menu` belongs to, the first page first.
    pub fn menu_pages(&self, menu: MenuId) -> Vec<MenuId> {
        let root = self.menu_root(menu);
        std::iter::once(root)
            .chain(
                self.menus
                    .iter()
                    .filter(|(id, found)| **id != root && found.page_of == Some(root))
                    .map(|(id, _)| *id),
            )
            .collect()
    }

    /// Sets a setting of the menu `menu` (`of` is where it is) to `value`, and that of its other pages that had the
    /// same: Encore's pages are one menu with one set of properties (docs/encore-behavior.md 9.34), and pages that
    /// differ in their sound or their play are no longer one menu on a Blu-ray disc (M6.898). `false`: no such menu.
    pub fn set_on_pages<T: Clone + PartialEq>(
        &mut self,
        menu: MenuId,
        value: &T,
        of: impl Fn(&mut Menu) -> &mut T,
    ) -> bool {
        let Some(before) = self.menu_mut(menu).map(|found| of(found).clone()) else {
            return false;
        };
        for page in self.menu_pages(menu) {
            let setting = self.menu_mut(page).map(&of);
            if let Some(setting) = setting.filter(|setting| **setting == before) {
                setting.clone_from(value);
            }
        }
        true
    }

    /// The page number of `menu`, counted from 0 as Encore does (0 for the first page).
    pub fn menu_page_number(&self, menu: MenuId) -> usize {
        self.menu_pages(menu)
            .iter()
            .position(|page| *page == menu)
            .unwrap_or(0)
    }

    /// Adds a page to the menu `menu` belongs to (Encore's 新規ページを追加): an empty menu (no buttons, texts or
    /// pictures) with the first page's background and settings. Returns the new page.
    pub fn add_menu_page(&mut self, menu: MenuId) -> Result<MenuId, ProjectError> {
        let root = self.menu_root(menu);
        let first = self
            .menu(root)
            .cloned()
            .ok_or_else(|| ProjectError::Invalid("menu does not exist".to_string()))?;
        let id = self.add_menu(Some(first.name.clone()))?;
        let page = self
            .menu_mut(id)
            .ok_or_else(|| ProjectError::Invalid("menu does not exist".to_string()))?;
        *page = Menu {
            id,
            buttons: Vec::new(),
            texts: Vec::new(),
            graphics: Vec::new(),
            default_button: 0,
            page_of: Some(root),
            // A page of a PSD shown by page shows only the layers its pages share (M10.27).
            psd_page: first.psd_page.map(|_| crate::menu::NO_PSD_PAGE),
            ..first
        };
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Link, MenuBackground, MenuLoops, Project};

    /// M6.898: a setting goes to the pages that have it as the page it is set on, whichever page that is; a page that
    /// was given its own keeps it.
    #[test]
    fn a_setting_goes_to_the_pages_that_had_the_same() -> Result<(), Box<dyn std::error::Error>> {
        let mut project = Project::default();
        let main = project.add_menu(None)?;
        let second = project.add_menu_page(main)?;
        let third = project.add_menu_page(main)?;
        let other = project.add_menu(None)?;
        let loops = |project: &Project| -> Vec<Option<MenuLoops>> {
            [main, second, third, other]
                .iter()
                .filter_map(|id| Some(project.menu(*id)?.loops))
                .collect()
        };
        let (once, forever) = (Some(MenuLoops::Once), Some(MenuLoops::Forever));
        assert!(project.set_on_pages(second, &once, |menu| &mut menu.loops));
        assert_eq!(loops(&project), [once, once, once, None]);
        project.menu_mut(third).ok_or("page")?.loops = None;
        assert!(project.set_on_pages(main, &forever, |menu| &mut menu.loops));
        assert_eq!(loops(&project), [forever, forever, None, None]);
        assert!(!project.set_on_pages(crate::MenuId(99), &once, |menu| &mut menu.loops));
        Ok(())
    }

    #[test]
    fn a_page_is_an_empty_menu_with_the_first_pages_look() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut project = Project::default();
        let main = project.add_menu(Some("Main".to_owned()))?;
        let _ = project.add_button(main, "Play".to_owned(), None, Link::Stop)?;
        if let Some(menu) = project.menu_mut(main) {
            menu.background = MenuBackground::Color { color: [0, 0, 80] };
            menu.end_action = Link::Stop;
        }
        let page = project.add_menu_page(main)?;
        let second = project.add_menu_page(page)?;

        let first = project.menu(page).ok_or("missing page")?;
        assert!(first.buttons.is_empty());
        assert_eq!(
            first.background,
            MenuBackground::Color { color: [0, 0, 80] }
        );
        assert_eq!(first.end_action, Link::Stop);
        assert_eq!(project.menu_pages(second), [main, page, second]);
        assert_eq!(project.menu_page_number(main), 0);
        assert_eq!(project.menu_page_number(second), 2);
        assert!(project.is_menu_page(page));
        assert!(!project.is_menu_page(main));

        // Removing the menu removes its pages.
        project.remove_menu(main)?;
        assert!(project.menus.is_empty());
        Ok(())
    }
}
