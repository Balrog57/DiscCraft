//! Commands that edit several buttons of a menu at once (paste, remove, move, align, distribute). Each is one
//! undo step.

use crate::params::{opt_value, req_str, req_u64, req_value};
use crate::{CommandResult, CommandSpec, Session};
use disccraft_project::{Align, Arrange, Axis, Button, Link, MenuId, Rect, arranged_order};
use serde_json::Value;

use super::{always_enabled, empty_object, object};

/// Batch button commands.
pub(crate) const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "menu.pasteButtons",
        label: "Paste Buttons",
        menu: &["Edit"],
        shortcut: None,
        params: r#"{"menu": id, "buttons": [{"label": string, "rect": {"x": int, "y": int, "w": int, "h": int}, "target"?: Link, "autoActivate"?: bool, "button"?: Button (the whole button copied, as a project saves it; placed at rect)}]}"#,
        enabled: always_enabled,
        run: run_paste,
        journal: true,
    },
    CommandSpec {
        id: "menu.removeButtons",
        label: "Delete Buttons",
        menu: &["Edit"],
        shortcut: None,
        params: r#"{"menu": id, "buttons": [index]}"#,
        enabled: always_enabled,
        run: run_remove,
        journal: true,
    },
    CommandSpec {
        id: "button.setRects",
        label: "Move Buttons",
        menu: &["Button"],
        shortcut: None,
        params: r#"{"menu": id, "rects": [{"button": index, "rect": {"x": int, "y": int, "w": int, "h": int}}]}"#,
        enabled: always_enabled,
        run: run_set_rects,
        journal: true,
    },
    CommandSpec {
        id: "menu.reorderButtons",
        label: "Reorder Button Numbers",
        menu: &["Menu"],
        shortcut: None,
        params: r#"{"menu": id, "order": [index]}"#,
        enabled: always_enabled,
        run: run_reorder,
        journal: true,
    },
    CommandSpec {
        id: "menu.arrangeButtons",
        label: "Arrange",
        menu: &["Object"],
        shortcut: None,
        params: r#"{"menu": id, "buttons": [index], "arrange": "front" | "forward" | "backward" | "back"}"#,
        enabled: always_enabled,
        run: run_arrange,
        journal: true,
    },
    CommandSpec {
        id: "menu.alignButtons",
        label: "Align",
        menu: &["Object"],
        shortcut: None,
        params: r#"{"menu": id, "buttons": [index], "align": "left" | "center" | "right" | "top" | "middle" | "bottom", "safeArea"?: bool}"#,
        enabled: always_enabled,
        run: run_align,
        journal: true,
    },
    CommandSpec {
        id: "menu.distributeButtons",
        label: "Distribute",
        menu: &["Object"],
        shortcut: None,
        params: r#"{"menu": id, "buttons": [index], "axis": "horizontal" | "vertical", "safeArea"?: bool}"#,
        enabled: always_enabled,
        run: run_distribute,
        journal: true,
    },
];

fn run_paste(session: &mut Session, params: &Value) -> CommandResult {
    let menu = MenuId(req_u64(params, "menu")?);
    let Value::Array(items) = req_value(params, "buttons")? else {
        return Err("parameter \"buttons\" must be an array".to_string());
    };
    let buttons = items
        .iter()
        .map(pasted_button)
        .collect::<Result<Vec<Button>, String>>()?;
    let added = session
        .project
        .paste_buttons(menu, buttons)
        .map_err(|error| error.to_string())?;
    let added: Vec<Value> = added
        .into_iter()
        .map(|index| Value::from(u64::try_from(index).unwrap_or(u64::MAX)))
        .collect();
    Ok(object(&[("buttons", Value::Array(added))]))
}

/// One element of `menu.pasteButtons`: with `button` (M6.579), the whole button copied (its effects, text format,
/// shadow, subpicture, video thumbnail, PSD button set…), placed at `rect`; without it, a plain button from `label`,
/// `rect`, `target` and `autoActivate`.
fn pasted_button(item: &Value) -> Result<Button, String> {
    let rect = rect_of(req_value(item, "rect")?)?;
    if let Some(whole) = opt_value(item, "button") {
        let mut button = serde_json::from_value::<Button>(whole.clone())
            .map_err(|error| format!("\"button\" must be a button: {error}"))?;
        button.rect = rect;
        return Ok(button);
    }
    let label = req_str(item, "label")?;
    let link = match opt_value(item, "target") {
        Some(value) => serde_json::from_value::<Link>(value.clone())
            .map_err(|error| format!("\"target\" must be a valid link: {error}"))?,
        None => Link::NotSet,
    };
    let auto_activate = item
        .get("autoActivate")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(Button {
        effects: Default::default(),
        name: String::new(),
        label,
        rect,
        link,
        auto_activate,
        override_link: None,
        highlight_group: 1,
        sync_name: true,
        name_from_link: false,
        routes: None,
        audio: None,
        subtitle: disccraft_project::SubtitleDefault::NoChange,
        kind: Default::default(),
        text_subpicture: false,
        transition: None,
        label_format: Default::default(),
        label_font_style: None,
        shadow: None,
        orientation: Default::default(),
        hidden: false,
        locked: false,
        thumbnail: None,
        subpicture: None,
        label_offset: [0, 0],
        thumbnail_offset: [0, 0],
        body: None,
        psd_layer: None,
    })
}

fn run_remove(session: &mut Session, params: &Value) -> CommandResult {
    let menu = MenuId(req_u64(params, "menu")?);
    let buttons = index_array(params, "buttons")?;
    session
        .project
        .remove_buttons(menu, &buttons)
        .map_err(|error| error.to_string())?;
    Ok(empty_object())
}

fn run_set_rects(session: &mut Session, params: &Value) -> CommandResult {
    let menu = MenuId(req_u64(params, "menu")?);
    let Value::Array(items) = req_value(params, "rects")? else {
        return Err("parameter \"rects\" must be an array".to_string());
    };
    let rects = items
        .iter()
        .map(|item| {
            let index = usize::try_from(req_u64(item, "button")?)
                .map_err(|_| "button index is too large".to_string())?;
            Ok((index, rect_of(req_value(item, "rect")?)?))
        })
        .collect::<Result<Vec<(usize, Rect)>, String>>()?;
    session
        .project
        .set_button_rects(menu, &rects)
        .map_err(|error| error.to_string())?;
    Ok(empty_object())
}

fn run_reorder(session: &mut Session, params: &Value) -> CommandResult {
    let menu = MenuId(req_u64(params, "menu")?);
    let order = index_array(params, "order")?;
    session
        .project
        .reorder_buttons(menu, &order)
        .map_err(|error| error.to_string())?;
    Ok(empty_object())
}

fn run_arrange(session: &mut Session, params: &Value) -> CommandResult {
    let menu = MenuId(req_u64(params, "menu")?);
    let buttons = index_array(params, "buttons")?;
    let name = req_str(params, "arrange")?;
    let arrange = Arrange::parse(&name)
        .ok_or_else(|| "\"arrange\" must be front, forward, backward or back".to_string())?;
    let count = session
        .project
        .menu(menu)
        .ok_or_else(|| format!("menu {} does not exist", menu.0))?
        .buttons
        .len();
    if buttons.is_empty() || buttons.iter().any(|index| *index >= count) {
        return Err("button index out of range".to_string());
    }
    let order = arranged_order(count, &buttons, arrange);
    session
        .project
        .reorder_buttons(menu, &order)
        .map_err(|error| error.to_string())?;
    Ok(empty_object())
}

fn run_align(session: &mut Session, params: &Value) -> CommandResult {
    let menu = MenuId(req_u64(params, "menu")?);
    let buttons = index_array(params, "buttons")?;
    let name = req_str(params, "align")?;
    let align = Align::parse(&name).ok_or_else(|| {
        "\"align\" must be left, center, right, top, middle or bottom".to_string()
    })?;
    let safe_area = opt_bool(params, "safeArea")?;
    session
        .project
        .align_buttons(menu, &buttons, align, safe_area)
        .map_err(|error| error.to_string())?;
    Ok(empty_object())
}

fn run_distribute(session: &mut Session, params: &Value) -> CommandResult {
    let menu = MenuId(req_u64(params, "menu")?);
    let buttons = index_array(params, "buttons")?;
    let name = req_str(params, "axis")?;
    let axis =
        Axis::parse(&name).ok_or_else(|| "\"axis\" must be horizontal or vertical".to_string())?;
    let safe_area = opt_bool(params, "safeArea")?;
    session
        .project
        .distribute_buttons(menu, &buttons, axis, safe_area)
        .map_err(|error| error.to_string())?;
    Ok(empty_object())
}

fn rect_of(value: &Value) -> Result<Rect, String> {
    serde_json::from_value::<Rect>(value.clone())
        .map_err(|error| format!("\"rect\" must be a rect: {error}"))
}

/// A required array of button indexes.
fn index_array(params: &Value, name: &str) -> Result<Vec<usize>, String> {
    let error = || format!("parameter \"{name}\" must be an array of button indexes");
    let Value::Array(values) = req_value(params, name)? else {
        return Err(error());
    };
    values
        .iter()
        .map(|value| {
            value
                .as_u64()
                .and_then(|index| usize::try_from(index).ok())
                .ok_or_else(error)
        })
        .collect()
}

/// An optional boolean, false when absent.
fn opt_bool(params: &Value, name: &str) -> Result<bool, String> {
    match opt_value(params, name) {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(format!("parameter \"{name}\" must be true or false")),
    }
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use serde_json::{Value, json};
    use std::error::Error;

    fn rects(session: &Session, menu: u64) -> Vec<(u16, u16)> {
        session
            .project
            .menu(disccraft_project::MenuId(menu))
            .map(|menu| {
                menu.buttons
                    .iter()
                    .map(|button| (button.rect.x, button.rect.y))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn new_menu(session: &mut Session, buttons: usize) -> Result<u64, Box<dyn Error>> {
        let created = session.execute("menu.create", &json!({}))?;
        let menu = created
            .get("menu")
            .and_then(Value::as_u64)
            .ok_or("missing menu")?;
        for index in 0..buttons {
            session.execute(
                "menu.addButton",
                &json!({ "menu": menu, "label": format!("B{index}") }),
            )?;
        }
        Ok(menu)
    }

    #[test]
    fn paste_and_remove_are_one_undo_step_each() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        let menu = new_menu(&mut session, 1)?;
        let pasted = session.execute(
            "menu.pasteButtons",
            &json!({ "menu": menu, "buttons": [
                { "label": "A", "rect": { "x": 10, "y": 20, "w": 100, "h": 40 }, "target": "stop" },
                { "label": "B", "rect": { "x": 10, "y": 80, "w": 100, "h": 40 } }
            ] }),
        )?;
        assert_eq!(pasted.get("buttons"), Some(&json!([1, 2])));
        assert_eq!(rects(&session, menu).len(), 3);

        session.execute(
            "menu.removeButtons",
            &json!({ "menu": menu, "buttons": [0, 2] }),
        )?;
        assert_eq!(rects(&session, menu), vec![(10, 20)]);

        session.undo()?;
        assert_eq!(rects(&session, menu).len(), 3);
        session.undo()?;
        assert_eq!(rects(&session, menu).len(), 1);

        let bad = session.execute(
            "menu.removeButtons",
            &json!({ "menu": menu, "buttons": ["x"] }),
        );
        assert!(bad.is_err());
        Ok(())
    }

    /// M6.579: a copied button keeps what it looks like (its effects, text format, PSD set and subpicture); only
    /// its place, its name and its hand-set routes are the copy's own.
    #[test]
    fn a_pasted_button_keeps_its_look() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        let menu = new_menu(&mut session, 1)?;
        let id = disccraft_project::MenuId(menu);
        let mut original = session
            .project
            .menu(id)
            .and_then(|menu| menu.buttons.first().cloned())
            .ok_or("missing button")?;
        original.label = "Back".to_string();
        original.label_font_style = Some("Bold".to_string());
        original.label_format.bold = true;
        original.effects.stroke = Some(disccraft_project::StrokeEffect {
            color: [1, 1, 1],
            opacity: 100,
            size: 3,
        });
        original.psd_layer = Some(42);
        original.routes = Some([1, 1, 1, 1]);
        let whole = serde_json::to_value(&original)?;
        let pasted = session.execute(
            "menu.pasteButtons",
            &json!({ "menu": menu, "buttons": [
                { "label": "Back", "rect": { "x": 300, "y": 200, "w": 100, "h": 40 }, "button": whole }
            ] }),
        )?;
        assert_eq!(pasted.get("buttons"), Some(&json!([1])));
        let copy = session
            .project
            .menu(id)
            .and_then(|menu| menu.buttons.get(1).cloned())
            .ok_or("missing copy")?;
        assert_eq!(copy.label, "Back");
        assert_eq!(copy.name, original.name, "Encore's copy keeps its name");
        assert_eq!(copy.label_font_style.as_deref(), Some("Bold"));
        assert!(copy.label_format.bold);
        assert_eq!(copy.effects, original.effects);
        assert_eq!(copy.psd_layer, Some(42));
        assert_eq!((copy.rect.x, copy.rect.y), (300, 200));
        assert_eq!(copy.routes, None);
        Ok(())
    }

    fn labels(session: &Session, menu: u64) -> Vec<String> {
        session
            .project
            .menu(disccraft_project::MenuId(menu))
            .map(|menu| {
                menu.buttons
                    .iter()
                    .map(|button| button.label.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn reorder_and_arrange_renumber_the_buttons() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        let menu = new_menu(&mut session, 3)?;
        session.execute(
            "menu.reorderButtons",
            &json!({ "menu": menu, "order": [2, 0, 1] }),
        )?;
        assert_eq!(labels(&session, menu), vec!["B2", "B0", "B1"]);
        session.execute(
            "menu.arrangeButtons",
            &json!({ "menu": menu, "buttons": [0], "arrange": "front" }),
        )?;
        assert_eq!(labels(&session, menu), vec!["B0", "B1", "B2"]);
        session.undo()?;
        assert_eq!(labels(&session, menu), vec!["B2", "B0", "B1"]);
        let bad = session.execute(
            "menu.reorderButtons",
            &json!({ "menu": menu, "order": [0, 1] }),
        );
        assert!(bad.is_err());
        let bad = session.execute(
            "menu.arrangeButtons",
            &json!({ "menu": menu, "buttons": [7], "arrange": "back" }),
        );
        assert!(bad.is_err());
        Ok(())
    }

    #[test]
    fn move_align_and_distribute() -> Result<(), Box<dyn Error>> {
        let mut session = Session::new();
        let menu = new_menu(&mut session, 3)?;
        session.execute(
            "button.setRects",
            &json!({ "menu": menu, "rects": [
                { "button": 0, "rect": { "x": 50, "y": 100, "w": 100, "h": 40 } },
                { "button": 2, "rect": { "x": 300, "y": 400, "w": 100, "h": 40 } }
            ] }),
        )?;
        assert_eq!(
            rects(&session, menu),
            vec![(50, 100), (160, 184), (300, 400)]
        );

        session.execute(
            "menu.alignButtons",
            &json!({ "menu": menu, "buttons": [0, 1, 2], "align": "left" }),
        )?;
        assert_eq!(rects(&session, menu), vec![(50, 100), (50, 184), (50, 400)]);

        session.execute(
            "menu.distributeButtons",
            &json!({ "menu": menu, "buttons": [0, 1, 2], "axis": "vertical" }),
        )?;
        // From 100 to 440; button 1 is 48 high (an added button), so the gaps are (340 - 128) / 2 = 106.
        assert_eq!(rects(&session, menu), vec![(50, 100), (50, 246), (50, 400)]);

        session.undo()?;
        session.undo()?;
        assert_eq!(
            rects(&session, menu),
            vec![(50, 100), (160, 184), (300, 400)]
        );

        let one = session.execute(
            "menu.alignButtons",
            &json!({ "menu": menu, "buttons": [1], "align": "top" }),
        );
        assert!(one.is_err());
        session.execute(
            "menu.alignButtons",
            &json!({ "menu": menu, "buttons": [1], "align": "top", "safeArea": true }),
        )?;
        // The title-safe area: 10% in from the top of the 480-line frame.
        assert_eq!(rects(&session, menu).get(1), Some(&(160, 48)));
        Ok(())
    }
}
