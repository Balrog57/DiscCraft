//! The words for sound DiscCraft has no decoder for (M6.962): DTS, Dolby TrueHD and MLP. M6.1041: and for the subtitles of a
//! video that its timeline did not get.

use crate::i18n::{tl, tlf};
use disccraft_engine::UndecodedMessage;
use serde_json::Value;

/// A refusal in the window's language.
pub(crate) fn words(message: &UndecodedMessage) -> String {
    match message {
        UndecodedMessage::Undecoded { name, kind } => tlf!(
            "{name}: DiscCraft cannot decode {kind} sound",
            name = name,
            kind = kind
        ),
        UndecodedMessage::Mixed { name } => tlf!(
            "{name}: DTS sound goes on the disc as it is, so it cannot be on one track with other sound",
            name = name
        ),
    }
}

/// A command's error `message` for the status bar: in the window's language when it is about such sound.
pub(crate) fn error_words(message: &str) -> String {
    if let Some(message) = disccraft_engine::undecoded_message(message) {
        return words(&message);
    }
    // M6.1062: a file the media reader could not open, which its error names by its whole path, twice.
    if let Some((path, _)) = message.split_once(": cannot be read as media") {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        return tlf!(
            "“{name}” cannot be read: it is damaged, of a kind DiscCraft does not know, or open in another program.",
            name = name
        );
    }
    if let Some((_, rest)) = message.split_once("io error at ")
        && let Some((path, reason)) = rest.split_once(": ")
    {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        return tlf!(
            "“{name}” cannot be opened: {reason}",
            name = name,
            reason = reason
        );
    }
    message.to_owned()
}

/// What to say of a command's `answer` about the sound of a video it put on a timeline: what was left out (M6.962), and
/// what goes on the disc as it is (M6.1040); and about its subtitles that were left out (M6.1041).
pub(crate) fn source_words(answer: &Value) -> Option<String> {
    let kinds = |name: &str| {
        let kinds = answer.get(name)?.as_array()?.iter();
        let kinds: Vec<&str> = kinds.filter_map(Value::as_str).collect();
        (!kinds.is_empty()).then(|| kinds.join(" / "))
    };
    let mut words = Vec::new();
    if let Some(kinds) = kinds("soundLeftOut") {
        words.push(tlf!(
            "The video's {kinds} sound was left out: DiscCraft cannot decode it",
            kinds = kinds
        ));
    }
    if let Some(kinds) = kinds("soundAsItIs") {
        words.push(tlf!(
            "The video's {kinds} sound goes on the disc as it is; DiscCraft does not play it",
            kinds = kinds
        ));
    }
    if answer.get("soundNotJoined").is_some() {
        words.push(
            tl!("The clip's sound was left out: DTS and other sound cannot be on one track")
                .to_string(),
        );
    }
    words.extend(subtitle_words(answer));
    (!words.is_empty()).then(|| words.join(" / "))
}

/// What to say of the subtitle tracks of a video that its timeline did not get, by a command's `answer` (M6.1041). (The
/// import of a Blu-ray names its streams itself, as text.)
pub(crate) fn subtitle_words(answer: &Value) -> Option<String> {
    let tracks = answer.get("subtitlesLeftOut")?.as_array()?;
    let of = |reason: &str| -> Vec<String> {
        let tracks = tracks.iter().filter(|track| {
            let why = track.get("why").and_then(Value::as_str);
            why == Some(reason)
        });
        tracks
            .filter_map(|track| {
                let format = track.get("format")?.as_str()?;
                let format = if format == "text" {
                    tl!("text")
                } else {
                    format
                };
                Some(match track.get("language").and_then(Value::as_str) {
                    Some(language) => format!("{format} ({language})"),
                    None => format.to_owned(),
                })
            })
            .collect()
    };
    let mut words = Vec::new();
    let unread = of("format");
    if !unread.is_empty() {
        words.push(tlf!(
            "Subtitles of the video left out: {tracks}. DiscCraft cannot read them",
            tracks = unread.join(", ")
        ));
    }
    let nothing = of("nothing");
    if !nothing.is_empty() {
        words.push(tlf!(
            "Subtitles of the video left out: {tracks}. They are empty or damaged",
            tracks = nothing.join(", ")
        ));
    }
    let past = of("full").len();
    if past > 0 {
        words.push(tlf!(
            "{n} subtitle tracks of the video left out: a timeline has at most 32",
            n = past
        ));
    }
    (!words.is_empty()).then(|| words.join(" / "))
}

/// What to say where a DTS track is to be played.
pub(crate) fn not_heard_words() -> String {
    tl!("This track's DTS sound is not heard here: it goes on the disc as it is").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Language, set_current};

    const GONE: &str =
        "unsupported: probe D:\\b\\a.mov: io error at D:\\b\\a.mov: gone (os error 2)";
    const UNREADABLE: &str =
        "unsupported: probe D:\\b\\a.mov: decode error: D:\\b\\a.mov: cannot be read as media";

    #[test]
    fn the_words_are_in_the_windows_language() {
        let mixed = UndecodedMessage::Mixed {
            name: "a.dts".to_owned(),
        };
        let undecoded = UndecodedMessage::Undecoded {
            name: "a.thd".to_owned(),
            kind: "Dolby TrueHD".to_owned(),
        };
        let answer = serde_json::json!({ "soundLeftOut": ["DTS", "Dolby TrueHD"] });
        let as_it_is = serde_json::json!({ "soundAsItIs": ["DTS"], "soundNotJoined": true });
        let track = |format: &str, why: &str| serde_json::json!({ "format": format, "language": "fra", "why": why });
        let subtitles = serde_json::json!({ "subtitlesLeftOut": [
            track("DVB", "format"), track("text", "nothing"), track("PGS", "full"), track("PGS", "full"),
        ] });
        let of_a_blu_ray = serde_json::json!({ "subtitlesLeftOut": ["PID 0x1200 (jpn)"] });
        assert_eq!(source_words(&of_a_blu_ray), None);
        for (language, is_ascii) in [(Language::Ja, false), (Language::En, true)] {
            set_current(language);
            for (text, named) in [
                (words(&mixed), "a.dts"),
                (words(&undecoded), "a.thd"),
                (source_words(&answer).unwrap_or_default(), "DTS / Dolby"),
                (source_words(&as_it_is).unwrap_or_default(), " / "),
                (not_heard_words(), "DTS"),
                (error_words(UNREADABLE).replace(['“', '”'], ""), "a.mov"),
                (
                    error_words(GONE).replace(['“', '”'], ""),
                    "gone (os error 2)",
                ),
                (source_words(&subtitles).unwrap_or_default(), "DVB (fra)"),
                (source_words(&subtitles).unwrap_or_default(), "2 "),
            ] {
                assert!(
                    text.contains(named) && text.is_ascii() == is_ascii,
                    "{text}"
                );
            }
        }
        set_current(Language::En);
        assert_eq!(
            error_words("asset 3 does not exist"),
            "asset 3 does not exist"
        );
        assert_eq!(source_words(&serde_json::json!({ "timeline": 3 })), None);
    }
}
