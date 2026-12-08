//! Menus a viewer cannot leave (M6.699, from GitHub PR #40 by Balrog57).
//!
//! A menu leads on when one of its buttons or its end action plays something (a title, a playlist, a chapter
//! playlist, a slideshow), stops, returns (to the last menu, or Resume), or opens a pop-up menu (it closes over the
//! title it shows on), or when it links to another menu that leads on. Menus that link only among themselves, every
//! button going to another menu of the group (the pages of a multi-page menu are menus like any other), keep the
//! viewer in menus for good: each reachable one gets a warning.

use crate::warning;
use disccraft_project::{Link, MenuId, Problem, Project};
use std::collections::{BTreeMap, BTreeSet};

/// Warns about each menu in `reachable` that no chain of links leads out of the menus from.
pub(crate) fn check(project: &Project, reachable: &BTreeSet<MenuId>, problems: &mut Vec<Problem>) {
    let ordinary: BTreeSet<MenuId> = project
        .menus
        .values()
        .filter(|menu| !menu.popup)
        .map(|menu| menu.id)
        .collect();
    // For each menu, the menus that link to it; and the menus with a link that leads out of the menus.
    let mut linked_from = BTreeMap::<MenuId, Vec<MenuId>>::new();
    let mut leading_on = BTreeSet::new();
    for menu in project
        .menus
        .values()
        .filter(|menu| ordinary.contains(&menu.id))
    {
        let links = menu.buttons.iter().map(|button| &button.link);
        for link in links.chain([&menu.end_action]) {
            match link {
                Link::Menu { id, .. } if ordinary.contains(id) => {
                    linked_from.entry(*id).or_default().push(menu.id);
                }
                // A pop-up menu is shown over a title and closes back to it.
                Link::Menu { id, .. } if project.menus.contains_key(id) => {
                    leading_on.insert(menu.id);
                }
                // Not set, or a menu that no longer exists (the project's own check reports both).
                Link::Menu { .. } | Link::NotSet => {}
                Link::Stop
                | Link::LastMenu
                | Link::Resume
                | Link::Timeline { .. }
                | Link::Playlist { .. }
                | Link::ChapterPlaylist { .. }
                | Link::Slideshow { .. } => {
                    leading_on.insert(menu.id);
                }
            }
        }
    }
    // Back from the menus that lead on: a menu that links to one leads on too. A closed group never gets in.
    let mut pending: Vec<MenuId> = leading_on.iter().copied().collect();
    while let Some(menu) = pending.pop() {
        for &previous in linked_from.get(&menu).into_iter().flatten() {
            if leading_on.insert(previous) {
                pending.push(previous);
            }
        }
    }
    for id in ordinary
        .intersection(reachable)
        .filter(|id| !leading_on.contains(id))
    {
        problems.push(warning(
            "menuWithoutExit",
            format!(
                "menu {} leads only to other menus: no link from it goes on to a title, stops or returns",
                id.0
            ),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::check;
    use disccraft_project::{Link, MenuId, Problem, Project, Severity};
    use std::collections::BTreeSet;
    use std::error::Error;
    use std::path::Path;

    fn to_menu(id: MenuId) -> Link {
        Link::Menu { id, button: None }
    }

    fn without_exit(problems: &[Problem]) -> usize {
        problems
            .iter()
            .filter(|problem| problem.code == "menuWithoutExit")
            .inspect(|problem| assert_eq!(problem.severity, Severity::Warning))
            .count()
    }

    fn all(project: &Project) -> BTreeSet<MenuId> {
        project.menus.keys().copied().collect()
    }

    /// Two menus linking only to each other are both reported; a Stop button on one clears both.
    #[test]
    fn a_closed_pair_of_menus_is_reported_until_one_leads_on() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let first = project.add_menu(Some("First".to_string()))?;
        let second = project.add_menu(Some("Second".to_string()))?;
        project.add_button(first, "Next".to_string(), None, to_menu(second))?;
        project.add_button(second, "Back".to_string(), None, to_menu(first))?;
        let mut problems = Vec::new();
        check(&project, &all(&project), &mut problems);
        assert_eq!(without_exit(&problems), 2);
        assert!(problems.iter().any(|problem| {
            problem
                .message
                .starts_with(&format!("menu {} leads only", first.0))
        }));

        project.add_button(second, "Stop".to_string(), None, Link::Stop)?;
        problems.clear();
        check(&project, &all(&project), &mut problems);
        assert_eq!(without_exit(&problems), 0, "{problems:?}");
        Ok(())
    }

    /// Pages of a multi-page menu are menus like any other: a loop through the pages with no way out is reported
    /// (pages used to count as a way out).
    #[test]
    fn a_loop_through_the_pages_of_a_menu_is_reported() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let first = project.add_menu(Some("Chapters".to_string()))?;
        let page = project.add_menu(Some("Chapters 2".to_string()))?;
        project.menu_mut(page).ok_or("missing menu")?.page_of = Some(first);
        project.add_button(first, "Next page".to_string(), None, to_menu(page))?;
        project.add_button(page, "Previous page".to_string(), None, to_menu(first))?;
        let mut problems = Vec::new();
        check(&project, &all(&project), &mut problems);
        assert_eq!(without_exit(&problems), 2);

        // A chapter button on the second page leads on: both pages are then fine.
        let asset = project.add_asset(Path::new("movie.mp4"))?;
        let title = project.add_timeline(asset, None)?;
        project.add_button(
            page,
            "Chapter 7".to_string(),
            None,
            Link::Timeline {
                id: title,
                chapter: 6,
            },
        )?;
        problems.clear();
        check(&project, &all(&project), &mut problems);
        assert_eq!(without_exit(&problems), 0, "{problems:?}");
        Ok(())
    }

    /// Ways on: a pop-up menu, Last Menu, Resume, an end action that plays a title (a menu that times out to it).
    #[test]
    fn popups_returns_and_end_actions_lead_on() -> Result<(), Box<dyn Error>> {
        let asset_project =
            |link: fn(MenuId, Link) -> (Link, Link)| -> Result<usize, Box<dyn Error>> {
                let mut project = Project::default();
                let asset = project.add_asset(Path::new("movie.mp4"))?;
                let title = project.add_timeline(asset, None)?;
                let menu = project.add_menu(Some("Main".to_string()))?;
                let popup = project.add_menu(Some("Pop-up".to_string()))?;
                project.menu_mut(popup).ok_or("missing menu")?.popup = true;
                let (button, end) = link(
                    popup,
                    Link::Timeline {
                        id: title,
                        chapter: 0,
                    },
                );
                project.add_button(menu, "Button".to_string(), None, button)?;
                project.menu_mut(menu).ok_or("missing menu")?.end_action = end;
                let mut problems = Vec::new();
                let reachable = BTreeSet::from([menu]);
                check(&project, &reachable, &mut problems);
                Ok(without_exit(&problems))
            };
        assert_eq!(asset_project(|popup, _| (to_menu(popup), Link::NotSet))?, 0);
        assert_eq!(asset_project(|_, _| (Link::LastMenu, Link::NotSet))?, 0);
        assert_eq!(asset_project(|_, _| (Link::Resume, Link::NotSet))?, 0);
        assert_eq!(asset_project(|_, title| (Link::NotSet, title))?, 0);
        // Only a link not set: nothing leads on (the button's own warning says why).
        assert_eq!(asset_project(|_, _| (Link::NotSet, Link::NotSet))?, 1);
        Ok(())
    }

    /// Only reachable menus are reported, and a pop-up menu is never.
    #[test]
    fn unreachable_menus_and_popups_are_left_out() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let first = project.add_menu(Some("First".to_string()))?;
        let second = project.add_menu(Some("Second".to_string()))?;
        project.add_button(first, "Next".to_string(), None, to_menu(second))?;
        project.add_button(second, "Back".to_string(), None, to_menu(first))?;
        let popup = project.add_menu(Some("Pop-up".to_string()))?;
        project.menu_mut(popup).ok_or("missing menu")?.popup = true;
        project.add_button(popup, "Back".to_string(), None, to_menu(first))?;
        let mut problems = Vec::new();
        check(&project, &BTreeSet::from([popup]), &mut problems);
        assert_eq!(without_exit(&problems), 0, "{problems:?}");
        Ok(())
    }
}
