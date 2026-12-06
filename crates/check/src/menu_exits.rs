//! Find reachable groups of ordinary menus with no authored way out.

use crate::warning;
use disccraft_project::{Link, MenuId, Problem, Project};
use std::collections::{BTreeMap, BTreeSet};

/// Reports menus for which every chain of authored links stays in the menus or has no target.
pub(crate) fn check(project: &Project, reachable: &BTreeSet<MenuId>, problems: &mut Vec<Problem>) {
    let ordinary: BTreeSet<_> = project
        .menus
        .values()
        .filter(|menu| !menu.popup && menu.page_of.is_none())
        .map(|menu| menu.id)
        .collect();
    let mut incoming = BTreeMap::<MenuId, Vec<MenuId>>::new();
    let mut exits = BTreeSet::new();
    for menu in project
        .menus
        .values()
        .filter(|menu| ordinary.contains(&menu.id))
    {
        let links = menu.buttons.iter().map(|button| &button.link);
        for link in links.chain([&menu.end_action]) {
            match link {
                Link::Menu { id, .. } if ordinary.contains(id) => {
                    incoming.entry(*id).or_default().push(menu.id);
                }
                Link::Menu { id, .. } if project.menus.contains_key(id) => {
                    // A pop-up has its own lifecycle and can be dismissed independently.
                    exits.insert(menu.id);
                }
                Link::Menu { .. } | Link::NotSet => {}
                _ => {
                    // Playback, an explicit stop, or a return that depends on the player context.
                    exits.insert(menu.id);
                }
            }
        }
    }

    // Work back from the menus with exits. A closed cycle never enters this set.
    let mut pending: Vec<_> = exits.iter().copied().collect();
    while let Some(menu) = pending.pop() {
        for &previous in incoming.get(&menu).into_iter().flatten() {
            if exits.insert(previous) {
                pending.push(previous);
            }
        }
    }
    for id in ordinary
        .intersection(reachable)
        .filter(|id| !exits.contains(id))
    {
        problems.push(warning(
            "menuWithoutExit",
            format!(
                "menu {} has no authored path to playback, stop, or return",
                id.0
            ),
        ));
    }
}

#[cfg(test)]
mod tests {
    use disccraft_project::{Link, Project, Severity};
    use std::{collections::BTreeSet, error::Error};

    #[test]
    fn warns_about_a_closed_cycle_and_clears_the_warning_when_it_has_an_exit()
    -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let first = project.add_menu(Some("First".to_string()))?;
        let second = project.add_menu(Some("Second".to_string()))?;
        for (src, dst) in [(first, second), (second, first)] {
            project.add_button(
                src,
                "Next menu".to_string(),
                None,
                Link::Menu {
                    id: dst,
                    button: None,
                },
            )?;
        }
        let reachable = BTreeSet::from([first, second]);
        let mut problems = Vec::new();
        super::check(&project, &reachable, &mut problems);
        assert_eq!(problems.len(), 2);
        assert!(
            problems
                .iter()
                .all(|p| p.severity == Severity::Warning && p.code == "menuWithoutExit")
        );

        project.add_button(second, "Stop".to_string(), None, Link::Stop)?;
        problems.clear();
        super::check(&project, &reachable, &mut problems);
        assert!(problems.is_empty());
        Ok(())
    }
}
