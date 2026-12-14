//! Which track a stream of a Blu-ray's playlist is once the playlist is a timeline (M6.1103).
//!
//! A disc's menu buttons choose the sound and the subtitles by the numbers the playlist gives its streams (M6.1026). The
//! timeline's tracks have numbers of their own, and some come later: DTS, the Dolby Digital beside Dolby TrueHD and the
//! subtitles are taken out of the disc while the window goes on, and one of them may turn out to hold nothing. Its track
//! never comes then, and every button behind it chose the next one. So what became of each stream is kept with the
//! [`Session`], and a button gets its number when the track is there.

use std::path::{Path, PathBuf};

use disccraft_project::{Menu, MenuId, SubtitleDefault, TimelineId};

use crate::Session;

/// What became of a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Came {
    /// This track of its kind (from 1).
    Track(u8),
    /// None yet: it is being taken out of the disc, into this file.
    Later(PathBuf),
    /// None.
    Left,
}

/// The streams that have tracks of a kind of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Sound,
    Subtitles,
}

/// What became of the streams of a playlist, each at its place in the playlist's lists, and the buttons that choose one.
#[derive(Debug, Clone, Default)]
pub(crate) struct Streams {
    pub(crate) sounds: Vec<Came>,
    pub(crate) subtitles: Vec<Came>,
    chosen: Vec<Chosen>,
}

/// A button's choice: its menu and its place there, and the stream's number (from 1).
#[derive(Debug, Clone, Copy)]
struct Chosen {
    button: (MenuId, usize),
    kind: Kind,
    stream: u16,
}

impl Streams {
    fn list(&mut self, kind: Kind) -> &mut Vec<Came> {
        match kind {
            Kind::Sound => &mut self.sounds,
            Kind::Subtitles => &mut self.subtitles,
        }
    }

    /// What became of the stream `stream` (from 1); `None` for one that is left out, and for a sound that is the only one.
    fn came(&self, kind: Kind, stream: u16) -> Option<&Came> {
        let (list, least) = match kind {
            Kind::Sound => (&self.sounds, 2),
            Kind::Subtitles => (&self.subtitles, 1),
        };
        let all = list.iter().filter(|came| **came != Came::Left).count();
        list.get(usize::from(stream.checked_sub(1)?))
            .filter(|came| **came != Came::Left && all >= least)
    }

    /// The number of its track, when it has one.
    fn track(&self, kind: Kind, stream: u16) -> Option<u8> {
        match self.came(kind, stream)? {
            Came::Track(number) => Some(*number),
            _ => None,
        }
    }

    /// Whether the tracks they became are still those of a timeline whose tracks are in `tracks`: none was taken away, and
    /// no other put in between.
    fn are_in(&self, streams: &Languages, tracks: &Languages) -> bool {
        let fits = |came: &[Came], streams: &[String], tracks: &[String]| {
            let is_there = |(came, language): (&Came, &String)| match came {
                Came::Track(number) => {
                    let track = usize::from(*number).checked_sub(1);
                    track.and_then(|track| tracks.get(track)) == Some(language)
                }
                Came::Later(_) | Came::Left => true,
            };
            came.len() == streams.len() && came.iter().zip(streams).all(is_there)
        };
        fits(&self.sounds, &streams.sounds, &tracks.sounds)
            && fits(&self.subtitles, &streams.subtitles, &tracks.subtitles)
    }
}

/// The languages of a playlist's streams or of a timeline's tracks (ISO 639-1; empty for none).
#[derive(Debug, Default)]
pub(crate) struct Languages {
    pub(crate) sounds: Vec<String>,
    pub(crate) subtitles: Vec<String>,
}

impl Languages {
    fn of_tracks(session: &Session, timeline: TimelineId) -> Self {
        let Some(timeline) = session.project.timeline(timeline) else {
            return Self::default();
        };
        let sounds = timeline.audio.iter().map(|track| track.language.clone());
        let subtitles = timeline.subtitles.iter();
        Self {
            sounds: sounds.collect(),
            subtitles: subtitles.map(|track| track.language.clone()).collect(),
        }
    }
}

/// Keeps what became of the streams of the playlist that `timeline` was made of.
pub(crate) fn keep(session: &mut Session, timeline: TimelineId, streams: Streams) {
    let _ = session.bluray_streams.insert(timeline, streams);
}

/// Finds what became of the streams (in the languages `streams`, as far as they `come`) for `timeline`, which the project
/// had already: what is known from when it was made, if its tracks are still the same ones. Else (the project was opened
/// since) they are told by their languages, where the timeline has as many tracks in one as there are streams.
pub(crate) fn find_again(
    session: &mut Session,
    timeline: TimelineId,
    streams: &Languages,
    come: (Vec<bool>, Vec<bool>),
) {
    let tracks = Languages::of_tracks(session, timeline);
    let known = session.bluray_streams.get(&timeline);
    if known.is_some_and(|known| known.are_in(streams, &tracks)) {
        return;
    }
    let found = Streams {
        sounds: by_language(&streams.sounds, &come.0, &tracks.sounds),
        subtitles: by_language(&streams.subtitles, &come.1, &tracks.subtitles),
        chosen: Vec::new(),
    };
    keep(session, timeline, found);
}

/// The track of each stream that comes, told by its language alone.
fn by_language(streams: &[String], come: &[bool], tracks: &[String]) -> Vec<Came> {
    let streams: Vec<(&String, &bool)> = streams.iter().zip(come).collect();
    let track = |place: usize, language: &String| -> Option<Came> {
        let is_one = |(other, comes): &&(&String, &bool)| **comes && *other == language;
        let before = streams.iter().take(place).filter(is_one).count();
        let own = (1_u8..).zip(tracks).filter(|(_, track)| *track == language);
        let own: Vec<u8> = own.map(|(number, _)| number).collect();
        (own.len() == streams.iter().filter(is_one).count())
            .then(|| own.get(before).copied().map(Came::Track))?
    };
    let came = |(place, (language, comes)): (usize, &(&String, &bool))| {
        comes.then(|| track(place, language)).flatten()
    };
    streams
        .iter()
        .enumerate()
        .map(|stream| came(stream).unwrap_or(Came::Left))
        .collect()
}

/// The button `button` (its menu, its place there) chooses the stream `stream` (a player's, from 1) of the first of
/// `titles` that has it: it gets its track's number, now or when the track is there.
pub(crate) fn choose(
    session: &mut Session,
    button: (MenuId, usize),
    titles: &[TimelineId],
    (kind, stream): (Kind, u16),
) {
    let of = |title: &TimelineId| {
        let streams = session.bluray_streams.get(title)?;
        streams.came(kind, stream)?;
        Some((*title, streams.track(kind, stream)))
    };
    let Some((title, track)) = titles.iter().find_map(of) else {
        return;
    };
    if let Some(streams) = session.bluray_streams.get_mut(&title) {
        streams.chosen.push(Chosen {
            button,
            kind,
            stream,
        });
    }
    set(session.project.menu_mut(button.0), button.1, kind, track);
}

/// The button `button` turns the subtitles off, when one of `titles` has some.
pub(crate) fn hide_subtitles(
    session: &mut Session,
    button: (MenuId, usize),
    titles: &[TimelineId],
) {
    let has_some = |title| {
        let streams = session.bluray_streams.get(title);
        streams.is_some_and(|streams| streams.subtitles.iter().any(|came| *came != Came::Left))
    };
    if titles.iter().any(has_some)
        && let Some(menu) = session.project.menu_mut(button.0)
        && let Some(button) = menu.buttons.get_mut(button.1)
    {
        button.subtitle = SubtitleDefault::Off;
    }
}

/// The stream taken out into `file` is the track of `timeline` behind `place` others of its kind now. The tracks behind it
/// have numbers one higher: the buttons go on choosing the streams they chose, and those of this one choose it. (A button
/// that chooses something else by now keeps that.)
pub(crate) fn laid(
    session: &mut Session,
    timeline: TimelineId,
    kind: Kind,
    (file, place): (&Path, usize),
) {
    let Some(streams) = session.bluray_streams.get_mut(&timeline) else {
        return;
    };
    let Ok(place) = u8::try_from(place) else {
        return;
    };
    let before = streams.clone();
    for came in streams.list(kind) {
        match came {
            Came::Track(number) if *number > place => *number = number.saturating_add(1),
            Came::Later(later) if later == file => *came = Came::Track(place.saturating_add(1)),
            _ => {}
        }
    }
    for chosen in before.chosen.iter().filter(|chosen| chosen.kind == kind) {
        let menu = session.project.menu_mut(chosen.button.0);
        let was = before.track(kind, chosen.stream);
        if menu
            .as_deref()
            .and_then(|menu| choice(menu, chosen.button.1, kind))
            == Some(was)
        {
            let now = streams.track(kind, chosen.stream);
            set(menu, chosen.button.1, kind, now);
        }
    }
}

/// The track of a kind that a button chooses (`Some(None)`: none); `None` when there is no such button, or it turns the
/// subtitles off.
fn choice(menu: &Menu, button: usize, kind: Kind) -> Option<Option<u8>> {
    let button = menu.buttons.get(button)?;
    match (kind, button.subtitle) {
        (Kind::Sound, _) => Some(button.audio),
        (_, SubtitleDefault::Stream(number)) => Some(Some(number)),
        (_, SubtitleDefault::NoChange) => Some(None),
        (_, SubtitleDefault::Off) => None,
    }
}

/// Makes a button choose the track `track` of a kind, or none.
fn set(menu: Option<&mut Menu>, button: usize, kind: Kind, track: Option<u8>) {
    let Some(button) = menu.and_then(|menu| menu.buttons.get_mut(button)) else {
        return;
    };
    match kind {
        Kind::Sound => button.audio = track,
        Kind::Subtitles => {
            button.subtitle = track.map_or(SubtitleDefault::NoChange, SubtitleDefault::Stream);
        }
    }
}
