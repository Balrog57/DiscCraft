//! Buttons the remote's arrow keys never reach (M6.698, from GitHub PR #39 by Balrog57).
//!
//! A viewer lands on a menu with one button highlighted: the menu's default button, or the button a link to the menu
//! names. From there the arrow keys follow the routes the disc carries (the automatic routing, or the buttons' own
//! routes when the menu does not route automatically). A button none of those starting buttons leads to by arrows is
//! out of reach of the arrow keys: a warning, not an error, since a DVD remote's number keys can still pick it.

use crate::warning;
use disccraft_project::{Link, Menu, MenuId, Problem, Project};
use std::collections::{BTreeMap, BTreeSet};

/// Warns about each button of a menu that no starting button reaches by the arrow keys.
pub(crate) fn check(project: &Project, problems: &mut Vec<Problem>) {
    let named = named_buttons(project);
    for menu in project.menus.values() {
        if !checked(project, menu) {
            continue;
        }
        let routes = disccraft_menu::button_routes(menu, &project.settings.routing);
        let mut starts = vec![opening_button(menu)];
        starts.extend(named.get(&menu.id).into_iter().flatten().copied());
        let reached = reachable_from(&starts, &routes);
        for index in 0..menu.buttons.len() {
            if reached.get(index) == Some(&false) {
                problems.push(warning(
                    "buttonUnreachable",
                    format!(
                        "menu {} button {index} cannot be reached with the arrow keys from the button the menu opens on",
                        menu.id.0
                    ),
                ));
            }
        }
    }
}

/// Whether a menu's routes are checked: one with two buttons or more, that is not a pop-up (nor a page of one: a
/// pop-up's highlight can stay where the viewer left it) and has no button that acts as soon as it is highlighted
/// (moving onto it leaves the menu, so the routes past it do not matter).
fn checked(project: &Project, menu: &Menu) -> bool {
    let popup = menu.popup
        || menu
            .page_of
            .and_then(|first| project.menus.get(&first))
            .is_some_and(|first| first.popup);
    menu.buttons.len() >= 2 && !popup && !menu.buttons.iter().any(|button| button.auto_activate)
}

/// The button a menu highlights when it is entered without one named: its default, or (as the disc does) the last
/// button when the default is out of range (the check reports that as an error of its own).
fn opening_button(menu: &Menu) -> usize {
    let last = menu.buttons.len().saturating_sub(1);
    usize::try_from(menu.default_button).map_or(last, |default| default.min(last))
}

/// For each menu, the buttons (zero-based) that links to it highlight on arrival.
fn named_buttons(project: &Project) -> BTreeMap<MenuId, BTreeSet<usize>> {
    let mut named = BTreeMap::<MenuId, BTreeSet<usize>>::new();
    for link in every_link(project) {
        if let Link::Menu {
            id,
            button: Some(button),
        } = link
            && let Ok(button) = usize::try_from(*button)
        {
            named.entry(*id).or_default().insert(button);
        }
    }
    named
}

/// Every link of the project: first play and its override, the title button, menus' end actions, overrides and
/// buttons, timelines' end actions, remotes, pop-up menus, overrides and parental alternatives, slideshows' end actions,
/// remotes and overrides, playlists' and chapter playlists' end actions (and the chapter playlists' overrides).
fn every_link(project: &Project) -> Vec<&Link> {
    let mut links = vec![&project.settings.first_play, &project.settings.title_remote];
    links.extend(project.settings.first_play_override.as_ref());
    for menu in project.menus.values() {
        links.push(&menu.end_action);
        links.extend(menu.override_link.as_ref());
        for button in &menu.buttons {
            links.push(&button.link);
            links.extend(button.override_link.as_ref());
        }
    }
    for timeline in project.timelines.values() {
        links.extend([
            &timeline.end_action,
            &timeline.menu_remote,
            &timeline.popup_menu,
            &timeline.parental_alternative,
        ]);
        links.extend(timeline.override_link.as_ref());
    }
    for show in project.slideshows.values() {
        links.extend([&show.end_action, &show.menu_remote]);
        links.extend(show.override_link.as_ref());
    }
    links.extend(project.playlists.values().map(|list| &list.end_action));
    for list in project.chapter_playlists.values() {
        links.push(&list.end_action);
        links.extend(list.override_link.as_ref());
    }
    links
}

/// The buttons the arrow keys reach from `starts` (zero-based). `routes` holds one-based button numbers (up, down,
/// left, right); 0 keeps the highlight where it is. Starting buttons out of range are left out.
fn reachable_from(starts: &[usize], routes: &[(u8, u8, u8, u8)]) -> Vec<bool> {
    let mut reached = vec![false; routes.len()];
    let mut pending = Vec::new();
    for &start in starts {
        if let Some(slot) = reached.get_mut(start).filter(|seen| !**seen) {
            *slot = true;
            pending.push(start);
        }
    }
    while let Some(index) = pending.pop() {
        let Some(&(up, down, left, right)) = routes.get(index) else {
            continue;
        };
        for target in [up, down, left, right] {
            let Some(next) = usize::from(target).checked_sub(1) else {
                continue;
            };
            if let Some(slot) = reached.get_mut(next).filter(|seen| !**seen) {
                *slot = true;
                pending.push(next);
            }
        }
    }
    reached
}

#[cfg(test)]
mod tests {
    use super::{check, reachable_from};
    use disccraft_project::{Link, MenuId, Problem, Project, Severity};
    use std::error::Error;

    /// A menu of three buttons routed by hand: every button's right goes to `rights[index]` (one-based, 0 nowhere).
    fn routed_menu(
        project: &mut Project,
        rights: [u8; 3],
        default: u32,
    ) -> Result<MenuId, Box<dyn Error>> {
        let id = project.add_menu(Some("Main".to_string()))?;
        for name in ["First", "Second", "Third"] {
            project.add_button(id, name.to_string(), None, Link::Stop)?;
        }
        let menu = project.menu_mut(id).ok_or("missing menu")?;
        menu.auto_route = false;
        menu.default_button = default;
        for (button, right) in menu.buttons.iter_mut().zip(rights) {
            button.routes = Some([0, 0, 0, right]);
        }
        Ok(id)
    }

    fn unreachable(problems: &[Problem]) -> Vec<&str> {
        problems
            .iter()
            .filter(|problem| problem.code == "buttonUnreachable")
            .inspect(|problem| assert_eq!(problem.severity, Severity::Warning))
            .map(|problem| problem.message.as_str())
            .collect()
    }

    /// The default button (the second) and the third reach each other; nothing leads to the first: it is named as
    /// `menu N button 0` (zero-based, the shape the check window reads the menu and button from).
    #[test]
    fn a_button_no_route_leads_to_is_reported() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let id = routed_menu(&mut project, [0, 3, 2], 1)?;
        let mut problems = Vec::new();
        check(&project, &mut problems);
        assert_eq!(
            unreachable(&problems),
            [format!(
                "menu {} button 0 cannot be reached with the arrow keys from the button the menu opens on",
                id.0
            )]
        );
        Ok(())
    }

    /// A link that opens the menu on the first button is a way in: the first button is then reached (and the
    /// buttons its routes lead to).
    #[test]
    fn a_button_a_link_opens_the_menu_on_is_reached() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let id = routed_menu(&mut project, [0, 3, 2], 1)?;
        let other = project.add_menu(Some("Other".to_string()))?;
        project.add_button(
            other,
            "Back".to_string(),
            None,
            Link::Menu {
                id,
                button: Some(0),
            },
        )?;
        let mut problems = Vec::new();
        check(&project, &mut problems);
        assert!(unreachable(&problems).is_empty(), "{problems:?}");
        Ok(())
    }

    /// Menus left out: one button only, a pop-up (and a page of one), a menu with a button that acts on highlight.
    #[test]
    fn single_buttons_popups_and_acting_buttons_are_left_out() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let id = routed_menu(&mut project, [0, 3, 2], 1)?;
        project.menu_mut(id).ok_or("missing menu")?.popup = true;
        let page = routed_menu(&mut project, [0, 3, 2], 1)?;
        project.menu_mut(page).ok_or("missing menu")?.page_of = Some(id);
        let acting = routed_menu(&mut project, [0, 3, 2], 1)?;
        if let Some(button) = project
            .menu_mut(acting)
            .ok_or("missing menu")?
            .buttons
            .first_mut()
        {
            button.auto_activate = true;
        }
        let single = project.add_menu(Some("Single".to_string()))?;
        project.add_button(single, "Only".to_string(), None, Link::Stop)?;
        project.menu_mut(single).ok_or("missing menu")?.auto_route = false;
        let mut problems = Vec::new();
        check(&project, &mut problems);
        assert!(unreachable(&problems).is_empty(), "{problems:?}");
        Ok(())
    }

    /// A page of an ordinary (not pop-up) multi-page menu is checked like any menu.
    #[test]
    fn a_page_of_an_ordinary_menu_is_checked() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let first = routed_menu(&mut project, [2, 3, 1], 0)?;
        let page = routed_menu(&mut project, [0, 3, 2], 1)?;
        project.menu_mut(page).ok_or("missing menu")?.page_of = Some(first);
        let mut problems = Vec::new();
        check(&project, &mut problems);
        assert_eq!(unreachable(&problems).len(), 1, "{problems:?}");
        Ok(())
    }

    /// Automatic routing over a plain layout reaches every button.
    #[test]
    fn automatic_routing_reaches_every_button() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let id = routed_menu(&mut project, [0, 3, 2], 1)?;
        project.menu_mut(id).ok_or("missing menu")?.auto_route = true;
        let mut problems = Vec::new();
        check(&project, &mut problems);
        assert!(unreachable(&problems).is_empty(), "{problems:?}");
        Ok(())
    }

    /// Several hops, a cycle, routes past the end and starting buttons out of range.
    #[test]
    fn routes_are_followed_without_looping() {
        let routes = [(0, 0, 0, 2), (0, 0, 1, 3), (0, 0, 2, 9)];
        assert_eq!(reachable_from(&[0], &routes), [true; 3]);
        assert_eq!(reachable_from(&[2, 7], &routes), [true; 3]);
        assert_eq!(reachable_from(&[7], &routes), [false; 3]);
    }
}
