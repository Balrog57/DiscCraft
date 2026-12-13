use crate::link::Link;
use crate::model::{AssetKind, DiscKind, MAX_AUDIO_TRACKS, Project};
use serde::{Deserialize, Serialize};

/// Problem severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    /// Blocking problem.
    Error,
    /// Non-blocking problem.
    Warning,
}

/// A validation problem.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    /// Problem severity.
    pub severity: Severity,
    /// Stable machine-readable code.
    pub code: String,
    /// Human-readable message.
    pub message: String,
}

/// Return true if any problem is an error.
pub fn has_errors(problems: &[Problem]) -> bool {
    problems.iter().any(|p| p.severity == Severity::Error)
}

fn error(code: &str, message: String) -> Problem {
    Problem {
        severity: Severity::Error,
        code: code.to_string(),
        message,
    }
}

fn warning(code: &str, message: String) -> Problem {
    Problem {
        severity: Severity::Warning,
        code: code.to_string(),
        message,
    }
}

impl Project {
    /// Validate the project and return all problems.
    pub fn check(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        self.check_ids(&mut problems);
        self.check_timelines(&mut problems);
        self.check_links(&mut problems);
        self.check_disc_limits(&mut problems);
        self.check_warnings(&mut problems);
        self.check_layer_break(&mut problems);
        crate::check_menu::check_menus(self, &mut problems);
        crate::check_lists::check_lists(self, &mut problems);
        problems
    }

    /// The manual layer break: its timeline must exist; it is used only by a dual-layer DVD (DVD9).
    fn check_layer_break(&self, problems: &mut Vec<Problem>) {
        let Some(point) = self.settings.layer_break else {
            return;
        };
        if self.timeline(point.timeline).is_none() {
            problems.push(error(
                "layerBreakTimeline",
                format!(
                    "the layer break's timeline {} does not exist",
                    point.timeline.0
                ),
            ));
        } else if point.time.0 < 0 {
            problems.push(error(
                "layerBreakTime",
                "the layer break time is before the timeline's start".to_string(),
            ));
        }
        if self.settings.kind != crate::DiscKind::Dvd
            || self.settings.capacity != crate::Capacity::Dvd9
        {
            problems.push(warning(
                "layerBreakUnused",
                "the manual layer break is used only for a dual-layer DVD (DVD9)".to_string(),
            ));
        }
    }

    fn check_ids(&self, problems: &mut Vec<Problem>) {
        for (id, asset) in &self.assets {
            if *id != asset.id {
                problems.push(error(
                    "idMismatch",
                    format!("asset key {} does not match id {}", id.0, asset.id.0),
                ));
            }
            if id.0 >= self.next_id {
                problems.push(error(
                    "nextId",
                    format!("asset id {} is not below next_id {}", id.0, self.next_id),
                ));
            }
        }

        for (id, timeline) in &self.timelines {
            if *id != timeline.id {
                problems.push(error(
                    "idMismatch",
                    format!("timeline key {} does not match id {}", id.0, timeline.id.0),
                ));
            }
            if id.0 >= self.next_id {
                problems.push(error(
                    "nextId",
                    format!("timeline id {} is not below next_id {}", id.0, self.next_id),
                ));
            }
        }

        for (id, menu) in &self.menus {
            if *id != menu.id {
                problems.push(error(
                    "idMismatch",
                    format!("menu key {} does not match id {}", id.0, menu.id.0),
                ));
            }
            if id.0 >= self.next_id {
                problems.push(error(
                    "nextId",
                    format!("menu id {} is not below next_id {}", id.0, self.next_id),
                ));
            }
        }
    }

    fn check_timelines(&self, problems: &mut Vec<Problem>) {
        for timeline in self.timelines.values() {
            // M6.579: an empty timeline (New Timeline with no video) has nothing to play until a video is put on it.
            if timeline.is_empty() {
                problems.push(error(
                    "emptyTimeline",
                    format!("timeline {} has no video", timeline.id.0),
                ));
            }
            for video in timeline.videos() {
                if !self.assets.contains_key(&video) {
                    problems.push(error(
                        "missingAsset",
                        format!(
                            "timeline {} references missing video asset {}",
                            timeline.id.0, video.0
                        ),
                    ));
                }
            }

            for track in &timeline.audio {
                for asset in track.assets() {
                    if !self.assets.contains_key(&asset) {
                        problems.push(error(
                            "missingAsset",
                            format!(
                                "timeline {} references missing audio asset {}",
                                timeline.id.0, asset.0
                            ),
                        ));
                    }
                }
            }

            for track in &timeline.subtitles {
                if !self.assets.contains_key(&track.asset) {
                    problems.push(error(
                        "missingAsset",
                        format!(
                            "timeline {} references missing subtitle asset {}",
                            timeline.id.0, track.asset.0
                        ),
                    ));
                }
                if let Some(reason) = track.spans_problem() {
                    problems.push(error(
                        "subtitleCues",
                        format!(
                            "timeline {} subtitle asset {}: {reason}",
                            timeline.id.0, track.asset.0
                        ),
                    ));
                }
            }

            match timeline.chapters.first() {
                Some(first) if first.time == crate::Tick::ZERO => {}
                _ => problems.push(error(
                    "firstChapter",
                    format!(
                        "timeline {} must start with a chapter at time zero",
                        timeline.id.0
                    ),
                )),
            }

            let mut previous: Option<crate::Tick> = None;
            for chapter in &timeline.chapters {
                if let Some(prev) = previous
                    && chapter.time <= prev
                {
                    problems.push(error(
                        "chapterOrder",
                        format!("timeline {} has non-ascending chapter times", timeline.id.0),
                    ));
                    break;
                }
                previous = Some(chapter.time);
            }
        }
    }

    fn check_links(&self, problems: &mut Vec<Problem>) {
        self.check_link(&self.settings.first_play, problems);
        self.check_link(&self.settings.title_remote, problems);
        if let Some(link) = &self.settings.first_play_override {
            self.check_link(link, problems);
        }

        for menu in self.menus.values() {
            self.check_link(&menu.end_action, problems);
            if let Some(link) = &menu.override_link {
                self.check_link(link, problems);
            }
            for button in &menu.buttons {
                if let Some(link) = &button.override_link {
                    self.check_link(link, problems);
                }
            }
        }
        for timeline in self.timelines.values() {
            self.check_link(&timeline.end_action, problems);
            self.check_link(&timeline.menu_remote, problems);
            self.check_link(&timeline.popup_menu, problems);
            self.check_link(&timeline.parental_alternative, problems);
            if let Some(link) = &timeline.override_link {
                self.check_link(link, problems);
            }
        }
        for slideshow in self.slideshows.values() {
            self.check_link(&slideshow.menu_remote, problems);
            if let Some(link) = &slideshow.override_link {
                self.check_link(link, problems);
            }
        }
        for playlist in self.chapter_playlists.values() {
            if let Some(link) = &playlist.override_link {
                self.check_link(link, problems);
            }
        }
    }

    /// Whether `link` points at something that exists in this project (a pasted button from another project may
    /// not).
    pub fn link_resolves(&self, link: &Link) -> bool {
        let mut problems = Vec::new();
        self.check_link(link, &mut problems);
        problems.is_empty()
    }

    fn check_link(&self, link: &Link, problems: &mut Vec<Problem>) {
        match link {
            Link::Timeline { id, chapter } => {
                let Some(timeline) = self.timelines.get(id) else {
                    problems.push(error(
                        "missingTarget",
                        format!("link targets missing timeline {}", id.0),
                    ));
                    return;
                };
                let chapter_index = usize::try_from(*chapter).unwrap_or(usize::MAX);
                if chapter_index >= timeline.chapters.len() {
                    problems.push(error(
                        "missingTarget",
                        format!("timeline {} has no chapter {}", id.0, chapter),
                    ));
                }
            }
            Link::Menu { id, .. } => {
                if !self.menus.contains_key(id) {
                    problems.push(error(
                        "missingTarget",
                        format!("link targets missing menu {}", id.0),
                    ));
                }
            }
            Link::Playlist { id } => {
                if !self.playlists.contains_key(id) {
                    problems.push(error(
                        "missingTarget",
                        format!("link targets missing playlist {id}"),
                    ));
                }
            }
            Link::ChapterPlaylist { id } => {
                if !self.chapter_playlists.contains_key(id) {
                    problems.push(error(
                        "missingTarget",
                        format!("link targets missing chapter playlist {id}"),
                    ));
                }
            }
            Link::Slideshow { id } => {
                if !self.slideshows.contains_key(id) {
                    problems.push(error(
                        "missingTarget",
                        format!("link targets missing slideshow {id}"),
                    ));
                }
            }
            Link::NotSet | Link::Stop | Link::LastMenu | Link::Resume => {}
        }
    }

    fn check_disc_limits(&self, problems: &mut Vec<Problem>) {
        // Neither kind of disc is written with more (M6.867: a Blu-ray was stopped by it at the end of its build).
        for timeline in self.timelines.values() {
            if timeline.audio.len() > MAX_AUDIO_TRACKS {
                problems.push(error(
                    "tooManyAudio",
                    format!("timeline {} has more than 8 audio tracks", timeline.id.0),
                ));
            }
        }
        if self.settings.kind != DiscKind::Dvd {
            return;
        }

        if self.timelines.len() > 99 {
            problems.push(error(
                "tooManyTitles",
                "DVD supports at most 99 titles".to_string(),
            ));
        }

        for timeline in self.timelines.values() {
            if timeline.chapters.len() > 99 {
                problems.push(error(
                    "tooManyChapters",
                    format!("timeline {} has more than 99 chapters", timeline.id.0),
                ));
            }
            if timeline.subtitles.len() > 32 {
                problems.push(error(
                    "tooManySubtitles",
                    format!(
                        "timeline {} has more than 32 subtitle tracks",
                        timeline.id.0
                    ),
                ));
            }
        }

        if self.settings.parental_level > 8 {
            problems.push(error(
                "badParentalLevel",
                format!(
                    "parental level {} is outside 1..=8",
                    self.settings.parental_level
                ),
            ));
        }

        // A title's own level (M6.363).
        let own_levels = self
            .timelines
            .values()
            .map(|timeline| (timeline.name.as_str(), timeline.parental_level))
            .chain(
                self.slideshows
                    .values()
                    .map(|show| (show.name.as_str(), show.parental_level)),
            )
            .chain(
                self.chapter_playlists
                    .values()
                    .map(|list| (list.name.as_str(), list.parental_level)),
            );
        for (name, level) in own_levels {
            if let Some(level) = level.filter(|level| *level > 8) {
                problems.push(error(
                    "badParentalLevel",
                    format!("the parental level {level} of \"{name}\" is outside 0..=8"),
                ));
            }
        }

        // M13.17: the chapters with a parental alternative.
        for timeline in self.timelines.values() {
            for parental in &timeline.parental_chapters {
                let alternative = self.assets.get(&parental.alternative);
                let wrong = if parental.chapter >= timeline.chapters.len() {
                    Some(format!("chapter {} does not exist", parental.chapter + 1))
                } else if !(2..=8).contains(&parental.level) {
                    Some(format!("level {} is outside 2..=8", parental.level))
                } else if alternative.is_none_or(|asset| asset.kind != AssetKind::Video) {
                    Some("its alternative is not a video".to_string())
                } else {
                    None
                };
                if let Some(wrong) = wrong {
                    problems.push(error(
                        "badParentalChapter",
                        format!("a parental alternative of \"{}\": {wrong}", timeline.name),
                    ));
                }
            }
            if timeline.parental_chapters.len() > crate::MAX_PARENTAL_CHAPTERS {
                problems.push(error(
                    "badParentalChapter",
                    format!(
                        "\"{}\" has more than {} chapters with a parental alternative",
                        timeline.name,
                        crate::MAX_PARENTAL_CHAPTERS
                    ),
                ));
            }
        }

        for region in &self.settings.regions {
            if !(1..=8).contains(region) {
                problems.push(error(
                    "badRegion",
                    format!("DVD region {} is outside 1..=8", region),
                ));
            }
        }
    }

    fn check_warnings(&self, problems: &mut Vec<Problem>) {
        if self.settings.first_play == Link::NotSet {
            problems.push(warning(
                "firstPlayNotSet",
                "first play is not set".to_string(),
            ));
        }

        for timeline in self.timelines.values() {
            if timeline.end_action == Link::NotSet {
                problems.push(warning(
                    "endActionNotSet",
                    format!("timeline {} end action is not set", timeline.id.0),
                ));
            }
        }

        for asset in self.assets.values() {
            if asset.offline {
                problems.push(warning(
                    "assetOffline",
                    format!("asset {} is offline", asset.id.0),
                ));
            }
            if let Some(cues) = &asset.cues
                && let Some(reason) = subtitle_cues_problem(cues)
            {
                problems.push(error(
                    "subtitleCues",
                    format!("subtitle asset {}: {reason}", asset.id.0),
                ));
            }
        }
    }
}

/// What is wrong with a subtitle asset's edited cues, if anything: too many, a cue that does not start before it
/// ends or starts before zero, or cues out of order. (Overlaps a subtitle file brought in are left as they were.)
fn subtitle_cues_problem(cues: &[crate::model::SubtitleCue]) -> Option<String> {
    if cues.len() > crate::model::MAX_SUBTITLE_CUES {
        return Some(format!(
            "more than {} subtitles",
            crate::model::MAX_SUBTITLE_CUES
        ));
    }
    if let Some(index) = cues
        .iter()
        .position(|cue| cue.start.0 < 0 || cue.end.0 <= cue.start.0)
    {
        return Some(format!(
            "subtitle {} does not start before it ends",
            index + 1
        ));
    }
    if let Some(index) = cues
        .windows(2)
        .position(|pair| matches!(pair, [a, b] if b.start.0 < a.start.0))
    {
        return Some(format!("subtitle {} is out of order", index + 2));
    }
    // A picture subtitle needs a file and a place of some size.
    if let Some(index) = cues.iter().position(|cue| {
        cue.image.as_ref().is_some_and(|image| {
            let [left, top, right, bottom] = image.area;
            image.path.is_empty() || left >= right || top >= bottom
        })
    }) {
        return Some(format!(
            "subtitle {}'s picture has no file or no place in the frame",
            index + 1
        ));
    }
    None
}

#[cfg(test)]
mod tests {

    use super::{Problem, Severity, has_errors};
    use crate::model::{AudioTrack, Chapter, Project};
    use crate::{AssetId, DiscKind, Link, Tick, TimelineId};
    use std::error::Error;
    use std::path::Path;

    fn valid_project() -> Result<Project, Box<dyn Error>> {
        let mut p = Project::default();
        let asset = p.add_asset(Path::new("movie.mp4"))?;
        let tl = p.add_timeline(asset, None)?;
        p.add_chapter(tl, Tick(100), None)?;
        Ok(p)
    }

    fn has_code(problems: &[Problem], code: &str) -> bool {
        problems.iter().any(|p| p.code == code)
    }

    fn has_warning_code(problems: &[Problem], code: &str) -> bool {
        problems
            .iter()
            .any(|p| p.code == code && p.severity == Severity::Warning)
    }

    #[test]
    fn valid_has_no_errors() -> Result<(), Box<dyn Error>> {
        let p = valid_project()?;
        let problems = p.check();
        assert!(!has_errors(&problems));
        Ok(())
    }

    #[test]
    fn id_mismatch() -> Result<(), Box<dyn Error>> {
        let mut p = valid_project()?;
        let asset = p.assets.get(&AssetId(1)).cloned().ok_or("missing asset")?;
        let _ = p.assets.remove(&AssetId(1));
        p.assets.insert(AssetId(5), asset);
        let problems = p.check();
        assert!(has_code(&problems, "idMismatch"));
        Ok(())
    }

    /// Neither kind of disc is written with a ninth audio track (M6.867).
    #[test]
    fn a_ninth_audio_track_is_an_error_on_both_kinds() -> Result<(), Box<dyn Error>> {
        for kind in [DiscKind::Dvd, DiscKind::BluRay] {
            let mut p = valid_project()?;
            p.settings.kind = kind;
            let timeline = p.timelines.values_mut().next().ok_or("no timeline")?;
            let track = AudioTrack {
                asset: AssetId(1),
                language: String::new(),
                stream: 0,
                start: 0,
                trim_start: 0,
                trim_end: None,
                more: Vec::new(),
            };
            timeline.audio = vec![track; 8];
            assert!(!has_code(&p.check(), "tooManyAudio"), "{kind:?}");
            let timeline = p.timelines.values_mut().next().ok_or("no timeline")?;
            timeline.audio.push(timeline.audio[0].clone());
            assert!(has_code(&p.check(), "tooManyAudio"), "{kind:?}");
        }
        Ok(())
    }

    #[test]
    fn next_id() -> Result<(), Box<dyn Error>> {
        let mut p = valid_project()?;
        p.next_id = 1;
        let problems = p.check();
        assert!(has_code(&problems, "nextId"));
        Ok(())
    }

    /// Edited subtitles must each start before they end, in order.
    #[test]
    fn edited_subtitles_are_checked() -> Result<(), Box<dyn Error>> {
        use crate::model::SubtitleCue;
        let mut p = valid_project()?;
        let cue = |start, end| SubtitleCue {
            start: Tick(start),
            end: Tick(end),
            text: "a".to_owned(),
            look: crate::CueLook::default(),
            image: None,
        };
        let asset = p.assets.get_mut(&AssetId(1)).ok_or("missing asset")?;
        asset.cues = Some(vec![cue(0, 10), cue(5, 20)]);
        assert!(!has_code(&p.check(), "subtitleCues"));
        for bad in [
            vec![cue(10, 10)],
            vec![cue(-1, 5)],
            vec![cue(20, 30), cue(0, 10)],
            // A picture with no place in the frame.
            vec![crate::model::SubtitleCue {
                image: Some(crate::CueImage {
                    path: "a.png".to_owned(),
                    area: [10, 0, 10, 480],
                    colors: crate::ImageCueColors {
                        background: [0, 0, 0],
                        fill: [255, 255, 255],
                        outline: [0, 0, 255],
                    },
                }),
                ..cue(0, 10)
            }],
        ] {
            let asset = p.assets.get_mut(&AssetId(1)).ok_or("missing asset")?;
            asset.cues = Some(bad);
            assert!(has_code(&p.check(), "subtitleCues"));
        }
        Ok(())
    }

    #[test]
    fn missing_asset() -> Result<(), Box<dyn Error>> {
        let mut p = valid_project()?;
        let _ = p.assets.remove(&AssetId(1));
        let problems = p.check();
        assert!(has_code(&problems, "missingAsset"));
        Ok(())
    }

    #[test]
    fn first_chapter() -> Result<(), Box<dyn Error>> {
        let mut p = valid_project()?;
        let tl = p.timeline_mut(TimelineId(2)).ok_or("missing timeline")?;
        tl.chapters.clear();
        let problems = p.check();
        assert!(has_code(&problems, "firstChapter"));
        Ok(())
    }

    #[test]
    fn chapter_order() -> Result<(), Box<dyn Error>> {
        let mut p = valid_project()?;
        let tl = p.timeline_mut(TimelineId(2)).ok_or("missing timeline")?;
        tl.chapters = vec![
            Chapter {
                time: Tick::ZERO,
                name: "Chapter 1".to_string(),
                poster: None,
            },
            Chapter {
                time: Tick(100),
                name: "Chapter 2".to_string(),
                poster: None,
            },
            Chapter {
                time: Tick(50),
                name: "Chapter 3".to_string(),
                poster: None,
            },
        ];
        let problems = p.check();
        assert!(has_code(&problems, "chapterOrder"));
        Ok(())
    }

    #[test]
    fn missing_target() -> Result<(), Box<dyn Error>> {
        let mut p = valid_project()?;
        p.settings.first_play = Link::Timeline {
            id: TimelineId(99),
            chapter: 0,
        };
        let problems = p.check();
        assert!(has_code(&problems, "missingTarget"));
        Ok(())
    }

    #[test]
    fn too_many_chapters() -> Result<(), Box<dyn Error>> {
        let mut p = valid_project()?;
        p.settings.kind = DiscKind::Dvd;
        let tl = p.timeline_mut(TimelineId(2)).ok_or("missing timeline")?;
        tl.chapters = (0..100)
            .map(|i| Chapter {
                time: Tick(i64::from(i)),
                name: format!("Chapter {}", i),
                poster: None,
            })
            .collect();
        let problems = p.check();
        assert!(has_code(&problems, "tooManyChapters"));
        Ok(())
    }

    #[test]
    fn bad_region() -> Result<(), Box<dyn Error>> {
        let mut p = valid_project()?;
        p.settings.regions = vec![9];
        let problems = p.check();
        assert!(has_code(&problems, "badRegion"));
        Ok(())
    }

    /// M14.2: the manual layer break's timeline must exist; on a single-layer disc it is unused (a warning). It
    /// round-trips through the project file and is left out of it when automatic.
    #[test]
    fn layer_break_is_checked_and_saved() -> Result<(), Box<dyn Error>> {
        let mut p = valid_project()?;
        let timeline = p.timelines.keys().next().copied().ok_or("no timeline")?;
        p.settings.capacity = crate::Capacity::Dvd9;
        p.settings.layer_break = Some(crate::LayerBreakPoint {
            timeline,
            time: Tick(5),
        });
        let problems = p.check();
        assert!(!has_errors(&problems));
        assert!(!has_code(&problems, "layerBreakUnused"));
        let text = serde_json::to_string(&p.settings)?;
        assert!(text.contains(r#""layerBreak":{"timeline":"#), "{text}");
        let back: crate::DiscSettings = serde_json::from_str(&text)?;
        assert_eq!(back.layer_break, p.settings.layer_break);

        p.settings.capacity = crate::Capacity::Dvd5;
        assert!(has_warning_code(&p.check(), "layerBreakUnused"));
        p.settings.layer_break = Some(crate::LayerBreakPoint {
            timeline: TimelineId(999),
            time: Tick(5),
        });
        assert!(has_code(&p.check(), "layerBreakTimeline"));
        p.settings.layer_break = None;
        assert!(!serde_json::to_string(&p.settings)?.contains("layerBreak"));
        Ok(())
    }

    #[test]
    fn first_play_not_set_is_warning() -> Result<(), Box<dyn Error>> {
        let p = valid_project()?;
        let problems = p.check();
        assert!(has_warning_code(&problems, "firstPlayNotSet"));
        assert!(!has_errors(&problems));
        Ok(())
    }
}
