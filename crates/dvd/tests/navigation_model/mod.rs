//! A small model of what a project's links, end actions, overrides and playlists mean to a viewer, and projects put
//! together at random: what a disc's navigation is compared with (the DVD's here, the Blu-ray's in `disccraft-bd`).

use disccraft_project::{DiscKind, Link, MenuId, PlaylistItem, Project, Tick, TimelineId};
use std::path::Path;

/// Where a viewer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    Menu(MenuId, u8),
    Title(PlaylistItem, u16),
    Stopped,
}

/// What ends: the place a link is followed from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum From {
    Menu,
    Title,
}

/// A viewer of `project`, following its links as the Properties panel names them.
#[derive(Debug, Clone)]
pub struct Viewer<'a> {
    project: &'a Project,
    pub at: At,
    last_menu: Option<MenuId>,
    /// The playlist that plays, and its item.
    queue: Option<(u64, usize)>,
    /// What replaces the end action of what plays now.
    instead: Option<Link>,
    /// What the Menu or Title key left: the title, its playlist and what replaces its end action.
    left: Option<(At, Option<(u64, usize)>, Option<Link>)>,
    /// Another title has played since: a Blu-ray player still has the one that was left to go back to, a DVD player does
    /// not, so what Resume does now is the player's.
    pub overtaken: bool,
    /// Links followed since the last key.
    pub steps: u32,
}

/// The override, when it applies: the link plays a title.
fn instead(link: &Link, other: Option<&Link>) -> Option<Link> {
    let plays = matches!(
        link,
        Link::Timeline { .. }
            | Link::Slideshow { .. }
            | Link::Playlist { .. }
            | Link::ChapterPlaylist { .. }
    );
    other
        .filter(|other| plays && **other != Link::NotSet)
        .cloned()
}

impl<'a> Viewer<'a> {
    pub fn start(project: &'a Project) -> Self {
        let mut viewer = Self {
            project,
            at: At::Stopped,
            last_menu: None,
            queue: None,
            instead: instead(
                &project.settings.first_play,
                project.settings.first_play_override.as_ref(),
            ),
            left: None,
            overtaken: false,
            steps: 0,
        };
        match &project.settings.first_play {
            // Nothing is set, or there is nothing to go back to yet: the first menu, else the first title.
            Link::NotSet | Link::LastMenu | Link::Resume => {
                if let Some(id) = project.menus.keys().next() {
                    viewer.show(*id, None);
                } else if let Some(id) = project.timelines.keys().next() {
                    viewer.play(PlaylistItem::Timeline(*id), 1);
                }
            }
            link => viewer.follow(&link.clone(), From::Title),
        }
        viewer
    }

    fn show(&mut self, id: MenuId, button: Option<u32>) {
        let menu = &self.project.menus[&id];
        let last = u32::try_from(menu.buttons.len()).unwrap().saturating_sub(1);
        let button = button
            .filter(|button| *button <= last)
            .unwrap_or(menu.default_button.min(last));
        self.at = At::Menu(id, u8::try_from(button + 1).unwrap());
        self.last_menu = Some(id);
        self.queue = None;
        self.instead = None;
    }

    fn play(&mut self, item: PlaylistItem, chapter: u16) {
        self.at = At::Title(item, chapter);
        self.overtaken |= self.left.take().is_some();
    }

    fn blu_ray(&self) -> bool {
        self.project.settings.kind == DiscKind::BluRay
    }

    fn follow(&mut self, link: &Link, from: From) {
        self.steps += 1;
        if self.steps > 100 {
            return;
        }
        match link {
            Link::Stop => self.at = At::Stopped,
            // A button that leads nowhere leaves its menu on screen.
            Link::NotSet if from == From::Menu => {}
            Link::NotSet => self.at = At::Stopped,
            Link::LastMenu => {
                let first = self.project.menus.keys().next();
                let menu = self.last_menu.or(first.copied()).unwrap();
                self.show(menu, None);
            }
            Link::Resume => match (from, self.left.take()) {
                (From::Menu, Some((at, queue, instead))) => {
                    (self.at, self.queue, self.instead) = (at, queue, instead);
                }
                // Nothing was left: the menu stays.
                (From::Menu, None) => {}
                (From::Title, _) => self.at = At::Stopped,
            },
            Link::Menu { id, button } => self.show(*id, *button),
            Link::Timeline { id, chapter } => self.play(
                PlaylistItem::Timeline(*id),
                u16::try_from(chapter + 1).unwrap(),
            ),
            Link::Slideshow { id } => self.play(PlaylistItem::Slideshow(*id), 1),
            Link::ChapterPlaylist { id } => self.play(PlaylistItem::ChapterPlaylist(*id), 1),
            Link::Playlist { id } => match self.project.playlists[id].items.first() {
                Some(first) => {
                    self.queue = Some((*id, 0));
                    self.play(*first, 1);
                }
                None => self.playlist_ends(*id),
            },
        }
    }

    fn playlist_ends(&mut self, id: u64) {
        self.queue = None;
        let end = self.project.playlists[&id].end_action.clone();
        let link = self.instead.take().unwrap_or(end);
        self.follow(&link, From::Title);
    }

    pub fn title_ends(&mut self) {
        let At::Title(item, _) = self.at else {
            return;
        };
        self.overtaken |= self.left.take().is_some();
        if let Some((id, index)) = self.queue {
            match self.project.playlists[&id].items.get(index + 1) {
                Some(next) => {
                    self.queue = Some((id, index + 1));
                    self.play(*next, 1);
                }
                None => self.playlist_ends(id),
            }
            return;
        }
        let (end, other) = match item {
            PlaylistItem::Timeline(id) => {
                let timeline = &self.project.timelines[&id];
                (&timeline.end_action, timeline.override_link.as_ref())
            }
            PlaylistItem::Slideshow(id) => {
                let show = &self.project.slideshows[&id];
                (&show.end_action, show.override_link.as_ref())
            }
            PlaylistItem::ChapterPlaylist(id) => {
                let list = &self.project.chapter_playlists[&id];
                (&list.end_action, list.override_link.as_ref())
            }
        };
        match self.instead.take() {
            Some(link) => self.follow(&link, From::Title),
            None => {
                self.instead = instead(end, other);
                self.follow(&end.clone(), From::Title);
            }
        }
    }

    pub fn enter(&mut self) {
        let At::Menu(id, button) = self.at else {
            return;
        };
        let pressed = &self.project.menus[&id].buttons[usize::from(button) - 1];
        self.instead = instead(&pressed.link, pressed.override_link.as_ref());
        self.follow(&pressed.link.clone(), From::Menu);
    }

    pub fn menu_times_out(&mut self) {
        let At::Menu(id, _) = self.at else {
            return;
        };
        let menu = &self.project.menus[&id];
        if menu.end_action == Link::Resume && self.left.is_none() && self.blu_ray() {
            // Nothing to go back to: the menu comes up again.
            self.show(id, None);
        } else if menu.end_action != Link::NotSet {
            self.instead = instead(&menu.end_action, menu.override_link.as_ref());
            self.follow(&menu.end_action.clone(), From::Menu);
        }
    }

    /// The remote's Menu key while a title plays.
    pub fn menu_key(&mut self) {
        let At::Title(item, _) = self.at else {
            return;
        };
        let remote = match item {
            PlaylistItem::Timeline(id) => &self.project.timelines[&id].menu_remote,
            PlaylistItem::ChapterPlaylist(id) => {
                let master = self.project.chapter_playlists[&id].timeline;
                &self.project.timelines[&master].menu_remote
            }
            PlaylistItem::Slideshow(id) => &self.project.slideshows[&id].menu_remote,
        };
        let nothing = match remote {
            Link::NotSet | Link::Resume => true,
            Link::LastMenu => self.project.menus.is_empty(),
            _ => false,
        };
        if nothing {
            return;
        }
        let left = (self.at, self.queue.take(), self.instead.take());
        self.follow(&remote.clone(), From::Title);
        if matches!(self.at, At::Menu(..)) {
            (self.left, self.overtaken) = (Some(left), false);
        }
    }

    /// The remote's Title key.
    pub fn title_key(&mut self) {
        let blu_ray = self.blu_ray();
        let menu = match &self.project.settings.title_remote {
            Link::Menu { id, button } => Some((*id, *button)),
            _ => self.project.menus.keys().next().map(|id| (*id, None)),
        };
        if self.at == At::Stopped {
            return;
        }
        let Some((menu, button)) = menu else {
            // A Blu-ray without menus starts again.
            if let Some(id) = self.project.timelines.keys().next().filter(|_| blu_ray) {
                (self.queue, self.instead) = (None, None);
                self.play(PlaylistItem::Timeline(*id), 1);
            }
            return;
        };
        if matches!(self.at, At::Title(..)) {
            self.left = Some((self.at, self.queue.take(), self.instead.take()));
            self.overtaken = false;
        }
        self.show(menu, button);
    }
}

/// Numbers that look random and are the same in every run.
pub struct Dice(pub u64);

impl Dice {
    pub fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from((self.0 >> 11) % u64::try_from(count.max(1)).unwrap()).unwrap()
    }

    pub fn one_in(&mut self, count: usize) -> bool {
        self.below(count) == 0
    }
}

/// The places links can lead to.
#[derive(Default)]
struct Places {
    /// With their numbers of buttons.
    menus: Vec<(MenuId, usize)>,
    timelines: Vec<(TimelineId, u32)>,
    slideshows: Vec<u64>,
    chapter_playlists: Vec<u64>,
    playlists: Vec<u64>,
}

impl Places {
    fn link(&self, dice: &mut Dice) -> Link {
        loop {
            let found = match dice.below(12) {
                0 => Some(Link::NotSet),
                1 => Some(Link::Stop),
                2 => (!self.menus.is_empty()).then_some(Link::LastMenu),
                3 => Some(Link::Resume),
                4 | 5 => {
                    let which = dice.below(self.menus.len());
                    self.menus.get(which).map(|(id, buttons)| {
                        let button = dice.below(2 * buttons);
                        Link::Menu {
                            id: *id,
                            button: (button < *buttons).then(|| u32::try_from(button).unwrap()),
                        }
                    })
                }
                6 => {
                    let which = dice.below(self.slideshows.len());
                    let id = self.slideshows.get(which);
                    id.map(|id| Link::Slideshow { id: *id })
                }
                7 => {
                    let which = dice.below(self.chapter_playlists.len());
                    let id = self.chapter_playlists.get(which);
                    id.map(|id| Link::ChapterPlaylist { id: *id })
                }
                8 | 9 => {
                    let which = dice.below(self.playlists.len());
                    let id = self.playlists.get(which);
                    id.map(|id| Link::Playlist { id: *id })
                }
                _ => {
                    let which = dice.below(self.timelines.len());
                    self.timelines.get(which).map(|(id, chapters)| {
                        let chapter = dice.below(usize::try_from(*chapters).unwrap());
                        Link::Timeline {
                            id: *id,
                            chapter: u32::try_from(chapter).unwrap(),
                        }
                    })
                }
            };
            if let Some(link) = found {
                return link;
            }
        }
    }

    fn other(&self, dice: &mut Dice) -> Option<Link> {
        dice.one_in(3).then(|| self.link(dice))
    }
}

/// A project of a few titles, slideshows, playlists and menus of the video `clip` (with a chapter every `step`) and the
/// picture `slide`, linked at random.
pub fn random_project(
    kind: DiscKind,
    (clip, slide): (&Path, &Path),
    step: Tick,
    dice: &mut Dice,
) -> Project {
    let mut project = Project::default();
    project.settings.kind = kind;
    let video = project.add_asset(clip).unwrap();
    let image = project.add_asset(slide).unwrap();
    let mut places = Places::default();
    for _ in 0..1 + dice.below(3) {
        let id = project.add_timeline(video, None).unwrap();
        let chapters = 1 + dice.below(4);
        for chapter in 1..chapters {
            let at = Tick(step.0 * i64::try_from(chapter).unwrap());
            let _ = project.add_chapter(id, at, None).unwrap();
        }
        places
            .timelines
            .push((id, u32::try_from(chapters).unwrap()));
    }
    for _ in 0..dice.below(3) {
        let id = project.add_slideshow(None).unwrap();
        for _ in 0..1 + dice.below(3) {
            let _ = project.add_slide(id, image, step).unwrap();
        }
        places.slideshows.push(id);
    }
    for _ in 0..dice.below(3) {
        let (master, chapters) = places.timelines[dice.below(places.timelines.len())];
        let id = project.add_chapter_playlist(master, None).unwrap();
        for _ in 0..1 + dice.below(4) {
            let chapter = dice.below(usize::try_from(chapters).unwrap());
            let chapter = u32::try_from(chapter).unwrap();
            let _ = project
                .add_chapter_playlist_entry(id, chapter, None)
                .unwrap();
        }
        places.chapter_playlists.push(id);
    }
    for _ in 0..dice.below(3) {
        let id = project.add_playlist(None).unwrap();
        for _ in 0..1 + dice.below(4) {
            let item = match dice.below(4) {
                0 if !places.slideshows.is_empty() => {
                    PlaylistItem::Slideshow(places.slideshows[dice.below(places.slideshows.len())])
                }
                1 if !places.chapter_playlists.is_empty() => PlaylistItem::ChapterPlaylist(
                    places.chapter_playlists[dice.below(places.chapter_playlists.len())],
                ),
                _ => PlaylistItem::Timeline(places.timelines[dice.below(places.timelines.len())].0),
            };
            let _ = project.add_playlist_entry(id, item, None).unwrap();
        }
        places.playlists.push(id);
    }
    for _ in 0..dice.below(4) {
        let id = project.add_menu(None).unwrap();
        places.menus.push((id, 1 + dice.below(4)));
    }
    for (menu, buttons) in &places.menus {
        project.menu_mut(*menu).unwrap().buttons.clear();
        for index in 0..*buttons {
            let link = places.link(dice);
            let rect = disccraft_project::Rect {
                x: 100,
                y: u32::try_from(60 + index * 90).unwrap().try_into().unwrap(),
                w: 200,
                h: 60,
            };
            let _ = project
                .add_button(*menu, format!("{index}"), Some(rect), link)
                .unwrap();
        }
        let end = if dice.one_in(2) {
            places.link(dice)
        } else {
            Link::NotSet
        };
        let (other, default) = (places.other(dice), dice.below(4));
        let found = project.menu_mut(*menu).unwrap();
        found.override_link = other;
        if end != Link::NotSet {
            found.duration_seconds = Some(10);
        }
        found.end_action = end;
        let last = found.buttons.len() - 1;
        found.default_button = u32::try_from(default.min(last)).unwrap();
        for button in &mut found.buttons {
            button.override_link = places.other(dice);
        }
    }
    for (id, _) in &places.timelines {
        let (end, other, remote) = (places.link(dice), places.other(dice), places.link(dice));
        let found = project.timeline_mut(*id).unwrap();
        found.end_action = end;
        found.override_link = other;
        found.menu_remote = remote;
    }
    for id in &places.slideshows {
        let (end, other) = (places.link(dice), places.other(dice));
        let remote = if dice.one_in(2) {
            Link::LastMenu
        } else {
            places.link(dice)
        };
        let found = project.slideshows.get_mut(id).unwrap();
        (found.end_action, found.override_link, found.menu_remote) = (end, other, remote);
    }
    for id in &places.chapter_playlists {
        let (end, other) = (places.link(dice), places.other(dice));
        let found = project.chapter_playlists.get_mut(id).unwrap();
        found.end_action = end;
        found.override_link = other;
    }
    for id in &places.playlists {
        project.playlists.get_mut(id).unwrap().end_action = places.link(dice);
    }
    project.settings.first_play = places.link(dice);
    project.settings.first_play_override = places.other(dice);
    if !places.menus.is_empty() && dice.one_in(2) {
        let (id, buttons) = places.menus[dice.below(places.menus.len())];
        let button = dice.below(2 * buttons);
        project.settings.title_remote = Link::Menu {
            id,
            button: (button < buttons).then(|| u32::try_from(button).unwrap()),
        };
    }
    project
}

/// The links of `project`, for a failure's message.
pub fn described(project: &Project) -> String {
    let mut lines = vec![format!(
        "  first play {:?} over {:?}, title key {:?}",
        project.settings.first_play,
        project.settings.first_play_override,
        project.settings.title_remote
    )];
    for (id, found) in &project.timelines {
        lines.push(format!(
            "  timeline {id}: {} chapters, end {:?} over {:?}, menu key {:?}",
            found.chapters.len(),
            found.end_action,
            found.override_link,
            found.menu_remote
        ));
    }
    for (id, found) in &project.slideshows {
        lines.push(format!(
            "  slideshow {id}: end {:?} over {:?}, menu key {:?}",
            found.end_action, found.override_link, found.menu_remote
        ));
    }
    for (id, found) in &project.chapter_playlists {
        lines.push(format!(
            "  chapter playlist {id} of {}: {:?}, end {:?} over {:?}",
            found.timeline, found.chapters, found.end_action, found.override_link
        ));
    }
    for (id, found) in &project.playlists {
        lines.push(format!(
            "  playlist {id}: {:?}, end {:?}",
            found.items, found.end_action
        ));
    }
    for (id, found) in &project.menus {
        lines.push(format!(
            "  menu {id}: default {}, end {:?} over {:?}",
            found.default_button, found.end_action, found.override_link
        ));
        for button in &found.buttons {
            lines.push(format!(
                "    button {:?} over {:?}",
                button.link, button.override_link
            ));
        }
    }
    lines.join("\n")
}
