//! Check the directional routes written to the disc.

use crate::warning;
use disccraft_project::{Problem, Project};

/// Reports buttons without a directional path from the menu's default selection.
pub(crate) fn check(project: &Project, problems: &mut Vec<Problem>) {
    for menu in project.menus.values() {
        // Pop-up pages can inherit the player selection. Auto-action buttons can
        // change the active menu as soon as the highlight reaches them.
        if menu.popup || menu.page_of.is_some() || menu.buttons.iter().any(|b| b.auto_activate) {
            continue;
        }
        let routes = disccraft_menu::button_routes(menu, &project.settings.routing);
        let Ok(start) = usize::try_from(menu.default_button) else {
            continue;
        };
        let reachable = reachable_from(start, &routes);
        for (index, button) in menu.buttons.iter().enumerate() {
            if reachable.get(index) == Some(&false) {
                problems.push(warning(
                    "buttonNotReachableFromDefault",
                    format!(
                        "menu {}: button {} (\"{}\") cannot be reached with the arrow keys from default button {}",
                        menu.id.0,
                        index + 1,
                        button.name,
                        start + 1
                    ),
                ));
            }
        }
    }
}

/// Routes contain one-based button numbers. Zero means the selection stays put.
fn reachable_from(start: usize, routes: &[(u8, u8, u8, u8)]) -> Vec<bool> {
    let mut reached = vec![false; routes.len()];
    let Some(initial) = reached.get_mut(start) else {
        return Vec::new();
    };
    *initial = true;
    let mut pending = vec![start];
    while let Some(index) = pending.pop() {
        let Some(&(up, down, left, right)) = routes.get(index) else {
            continue;
        };
        for target in [up, down, left, right] {
            let Some(next) = usize::from(target).checked_sub(1) else {
                continue;
            };
            if let Some(visited) = reached.get_mut(next).filter(|visited| !**visited) {
                *visited = true;
                pending.push(next);
            }
        }
    }
    reached
}

#[cfg(test)]
mod tests {
    use disccraft_project::{Link, Project, Severity};
    use std::error::Error;

    #[test]
    fn checks_authored_routes_from_the_configured_default() -> Result<(), Box<dyn Error>> {
        let mut project = Project::default();
        let id = project.add_menu(Some("Main".to_string()))?;
        for name in ["Isolated", "Default", "Next"] {
            project.add_button(id, name.to_string(), None, Link::Stop)?;
        }
        let menu = project.menu_mut(id).ok_or("missing menu")?;
        menu.auto_route = false;
        menu.default_button = 1;
        for (button, route) in menu.buttons.iter_mut().zip([0, 3, 2]) {
            button.routes = Some([0, 0, 0, route]);
        }
        let mut problems = Vec::new();
        super::check(&project, &mut problems);
        assert!(matches!(
            problems.as_slice(),
            [problem] if problem.severity == Severity::Warning
                && problem.code == "buttonNotReachableFromDefault"
                && problem.message.contains("button 1")
                && problem.message.contains("default button 2")
        ));
        Ok(())
    }

    #[test]
    fn follows_multiple_hops_without_looping() {
        let routes = [(0, 0, 0, 2), (0, 0, 1, 3), (0, 0, 2, 0)];
        assert_eq!(super::reachable_from(0, &routes), [true; 3]);
    }
}
