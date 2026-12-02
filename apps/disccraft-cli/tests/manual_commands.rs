//! M15.28: the user manual's last chapter lists every engine command (`docs/manual/<lang>/25-commands.md`), made from
//! the engine's own list, so that a command added, renamed or given other parameters fails here until the chapter is
//! made again: `DISCCRAFT_UPDATE_MANUAL=1 cargo test -p disccraft-cli --test manual_commands` writes it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The repository's root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// The window's Japanese names by their English source (DiscCraft's catalog over the shared one).
fn japanese() -> BTreeMap<String, String> {
    let folder = root()
        .join("crates")
        .join("ui-egui")
        .join("i18n")
        .join("locales")
        .join("ja");
    let mut table = BTreeMap::new();
    for name in ["common.tsv", "disccraft.tsv"] {
        let text = std::fs::read_to_string(folder.join(name)).unwrap_or_default();
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            let columns: Vec<&str> = line.split('\t').collect();
            if let [context, source, translation, ..] = columns.as_slice()
                && !context.starts_with('@')
                && !source.is_empty()
            {
                table.insert((*source).to_owned(), (*translation).to_owned());
            }
        }
    }
    table
}

/// What each group of commands (the id's first part) is about, in English and Japanese.
const GROUPS: &[(&str, &str, &str)] = &[
    ("file", "Projects", "プロジェクト"),
    (
        "project",
        "The Project panel and checking",
        "プロジェクトパネルとチェック",
    ),
    ("edit", "Undo and redo", "取り消しとやり直し"),
    ("asset", "Assets", "アセット"),
    ("timeline", "Timelines", "タイムライン"),
    ("subtitle", "Subtitles", "字幕"),
    ("colorset", "Subtitle color sets", "字幕のカラーセット"),
    ("slideshow", "Slideshows", "スライドショー"),
    ("playlist", "Playlists", "プレイリスト"),
    (
        "chapterplaylist",
        "Chapter playlists",
        "チャプタープレイリスト",
    ),
    ("menu", "Menus", "メニュー"),
    ("button", "Buttons", "ボタン"),
    ("menucolorset", "Menu color sets", "メニューのカラーセット"),
    ("library", "The Library", "ライブラリ"),
    (
        "nav",
        "First play and the title button",
        "ファーストプレイとタイトルボタン",
    ),
    ("flowchart", "The Flowchart", "フローチャート"),
    ("disc", "The disc", "ディスク"),
    ("bluray", "Blu-ray discs", "Blu-ray のディスク"),
    ("filmcraft", "FilmCraft", "FilmCraft"),
    ("preview", "The Project Preview", "プロジェクトプレビュー"),
    ("build", "Building", "ビルド"),
];

/// A shortcut as a Mac menu shows it (as craft-keymap writes it there): the modifiers as ⌃⌥⇧⌘, in that order and
/// glued before the key (Ctrl is ⌘, the command key), and the editing keys as their glyphs.
fn mac_keys(keys: &str) -> String {
    let mut parts: Vec<&str> = keys.split('+').collect();
    let key = parts.pop().unwrap_or_default();
    let mut glyphs: Vec<char> = parts
        .iter()
        .filter_map(|part| match *part {
            "Ctrl" => Some('⌘'),
            "Alt" => Some('⌥'),
            "Shift" => Some('⇧'),
            _ => None,
        })
        .collect();
    glyphs.sort_by_key(|glyph| "⌃⌥⇧⌘".chars().position(|order| order == *glyph));
    let key = match key {
        "Delete" => "⌦",
        "Backspace" => "⌫",
        "Escape" | "Esc" => "⎋",
        "Enter" => "↩",
        "Tab" => "⇥",
        other => other,
    };
    glyphs.into_iter().collect::<String>() + key
}

/// The chapter in `lang` (`en` or `ja`).
fn chapter(lang: &str) -> String {
    let ja = japanese();
    let name = |text: &str| -> String {
        if lang == "ja" {
            ja.get(text).cloned().unwrap_or_else(|| text.to_owned())
        } else {
            text.to_owned()
        }
    };
    let commands = disccraft_engine::commands();
    let mut out = String::new();
    if lang == "ja" {
        out.push_str(
            "# 25. コマンドの一覧\n\n\
             [目次](README.md) ・ 前の章: [24. 用語集](24-glossary.md#24-用語集) ・ 次の章: [26. 画面の項目の一覧](26-screen-reference.md#26-画面の項目の一覧)\n\n\
             > **この章でできること**\n\
             >\n\
             > - DiscCraft のすべてのコマンドと、そのパラメーターを調べる\n\n\
             DiscCraft のすべての操作はエンジンのコマンドで、画面からも、コマンドライン（`disccraft-cli exec` / `run`、\
             [20 章](20-command-line.md#20-コマンドラインとスクリプト)）と MCP（[21 章](21-mcp.md#21-ai-エージェントから使うmcp)）からも\
             同じことができる。この章は `disccraft-cli commands` が出す一覧と同じもので、DiscCraft のコマンドから作っている。\n\n\
             > **詳しく**\n\
             >\n\
             > - 各行は、コマンドの ID、名前（取り消しの履歴に出る名前）、パラメーター（JSON。英語のまま）\n\
             > - `\"名前\"?:` の `?` は省いてよいもの、`id` はプロジェクトの項目の番号（コマンドの結果や `project.inspect` で分かる）\n\
             > - 「取り消せない」と書いたコマンドは、取り消しの履歴に入らない（ファイルの書き出し、ビルド、プレビューなど）\n",
        );
    } else {
        out.push_str(
            "# 25. Command Reference\n\n\
             [Contents](README.md) · Previous: [24. Glossary](24-glossary.md#24-glossary) · Next: [26. Screen Reference](26-screen-reference.md#26-screen-reference)\n\n\
             > **In this chapter**\n\
             >\n\
             > - Look up every DiscCraft command and its parameters\n\n\
             Everything DiscCraft does is an engine command, and the same can be done from the window, from the command line\n\
             (`disccraft-cli exec` / `run`, [chapter 20](20-command-line.md#20-command-line-and-scripts)) and through MCP\n\
             ([chapter 21](21-mcp.md#21-using-disccraft-from-ai-agents-mcp)). This chapter is the list `disccraft-cli commands`\n\
             prints, made from DiscCraft's commands.\n\n\
             > **Details**\n\
             >\n\
             > - Each line is a command's id, its name (the name the undo history shows) and its parameters (JSON)\n\
             > - The `?` of `\"name\"?:` marks one that can be left out; an `id` is the number of a project item (a command's\n\
             >   result or `project.inspect` tells it)\n\
             > - A command marked \"not undoable\" does not go into the undo history (writing files, building, the preview and so on)\n",
        );
    }
    for (number, (prefix, english, japanese_title)) in GROUPS.iter().enumerate() {
        let group: Vec<_> = commands
            .iter()
            .filter(|spec| spec.id.split('.').next() == Some(prefix))
            .collect();
        if group.is_empty() {
            continue;
        }
        let title = if lang == "ja" {
            japanese_title
        } else {
            english
        };
        out.push_str(&format!("\n## 25.{} {title} (`{prefix}`)\n\n", number + 1));
        for spec in group {
            let menu = if spec.menu.is_empty() {
                String::new()
            } else {
                let path: Vec<String> = spec.menu.iter().map(|part| name(part)).collect();
                if lang == "ja" {
                    format!("（{}）", path.join(" ▸ "))
                } else {
                    format!(" ({})", path.join(" ▸ "))
                }
            };
            let undo = match (spec.journal, lang) {
                (true, _) => "",
                (false, "ja") => "。取り消せない",
                (false, _) => "; not undoable",
            };
            let shortcut = spec
                .shortcut
                .map(|keys| {
                    let mac = mac_keys(keys);
                    match (lang, mac == keys) {
                        ("ja", true) => format!("。{keys}"),
                        ("ja", false) => format!("。{keys}（Mac は {mac}）"),
                        (_, true) => format!("; {keys}"),
                        (_, false) => format!("; {keys} (Mac: {mac})"),
                    }
                })
                .unwrap_or_default();
            out.push_str(&format!(
                "- `{}` — {}{menu}{shortcut}{undo}  \n  `{}`\n",
                spec.id,
                name(spec.label),
                spec.params.replace('`', "'")
            ));
        }
    }
    out
}

#[test]
fn mac_shortcuts_are_written_as_its_menus_write_them() {
    assert_eq!(mac_keys("Ctrl+Shift+S"), "⇧⌘S");
    assert_eq!(mac_keys("Shift+Ctrl+V"), "⇧⌘V");
    assert_eq!(mac_keys("Ctrl+Alt+Space"), "⌥⌘Space");
    assert_eq!(mac_keys("Shift+Delete"), "⇧⌦");
    assert_eq!(mac_keys("C"), "C");
}

#[test]
fn the_manual_lists_every_command() {
    // Every command belongs to a group the chapter names.
    for spec in disccraft_engine::commands() {
        let prefix = spec.id.split('.').next().unwrap_or_default();
        assert!(
            GROUPS.iter().any(|(group, _, _)| *group == prefix),
            "{} is in no group of the manual's command chapter",
            spec.id
        );
    }
    let update = std::env::var_os("DISCCRAFT_UPDATE_MANUAL").is_some();
    for lang in ["ja", "en"] {
        let path = root()
            .join("docs")
            .join("manual")
            .join(lang)
            .join("25-commands.md");
        let wanted = chapter(lang);
        if update {
            assert!(std::fs::write(&path, &wanted).is_ok(), "{}", path.display());
            continue;
        }
        let found = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            found == wanted,
            "{} is not the engine's command list: make it again with \
             DISCCRAFT_UPDATE_MANUAL=1 cargo test -p disccraft-cli --test manual_commands",
            path.display()
        );
    }
}
