//! Checks of the streams themselves (Encore's 高すぎるタイムラインビットレート and 字幕テキストのオーバーフロー).

use crate::warning;
use disccraft_dvd::TimelineRate;
use disccraft_project::{DiscKind, Problem, Project};

/// Appends the timelines whose streams ask more of a disc than it plays, and the subtitles whose text does not fit or
/// cannot be drawn.
pub(crate) fn check(project: &Project, problems: &mut Vec<Problem>) {
    if project.settings.kind == DiscKind::Dvd {
        for rate in disccraft_dvd::timeline_rates(project) {
            if let Some(problem) = rate_problem(&rate) {
                problems.push(problem);
            }
        }
        // (One over the limit is said above, and one that cannot be sent at all stops the build.)
        let barely = disccraft_dvd::barely_sent(project).into_iter();
        problems.extend(
            barely
                .filter(|rate| rate.total() <= TimelineRate::LIMIT)
                .map(|rate| too_high(&rate)),
        );
        // (M6.1037: what is converted has no rate yet; some sound leaves it next to none.)
        let small = disccraft_dvd::rooms_too_small(project).into_iter();
        problems.extend(small.map(|(timeline, room)| {
            let text = format!(
                "timeline {} has sound whose packs leave its video only {room} bits per second",
                timeline.0
            );
            warning("timelineBitrateTooHigh", text)
        }));
        let long = disccraft_dvd::long_gops(project).into_iter();
        problems.extend(long.map(|(asset, misfit)| {
            let text = format!("asset {} {misfit}, and is converted for it", asset.0);
            warning("longGop", text)
        }));
    }
    let long = disccraft_dvd::bd_long_gops(project).into_iter();
    problems.extend(long.map(|(asset, gop)| {
        let place = disccraft_project::format_time(gop.start, &project.settings);
        let text = format!(
            "asset {} has a GOP of {} frames at {place} of the file, more than the {} of a Blu-ray, and goes on the disc as it is",
            asset.0, gop.frames, gop.most
        );
        warning("bdLongGop", text)
    }));
    // (What cannot be in time stops the build: M6.1031.)
    let over = disccraft_dvd::clips_over_room(project).into_iter();
    let over = over.filter(|over| over.over != disccraft_dvd::OverRoom::AsItIs);
    problems.extend(over.map(|over| {
        let problem = over.problem(&project.settings);
        warning(
            "timelineBitrateTooHigh",
            format!("timeline {} {problem}", over.timeline.0),
        )
    }));
    check_gaps(project, problems);
    check_characters(project, problems);
    for overflow in disccraft_dvd::streams::overflowing_subtitles(project) {
        // One result a subtitle, with its track and its in and out points, as Encore lists them.
        let place = match overflow.span {
            Some((start, end)) => format!(
                "subtitle track {}, {} to {}",
                overflow.track,
                disccraft_project::format_time(start, &project.settings),
                disccraft_project::format_time(end, &project.settings)
            ),
            None => format!("slide {}", overflow.number),
        };
        problems.push(warning(
            "subtitleTextOverflow",
            format!(
                "{} {} subtitle overflow: {place}",
                overflow.kind, overflow.id
            ),
        ));
    }
}

/// The most characters a problem names.
const MOST_CHARACTERS: usize = 8;

/// Characters with their numbers, as a window has no font for them either; the first few.
fn named(characters: &[char]) -> String {
    let mut named: Vec<String> = characters
        .iter()
        .take(MOST_CHARACTERS)
        .map(|c| format!("{c} (U+{:04X})", u32::from(*c)))
        .collect();
    if characters.len() > MOST_CHARACTERS {
        named.push("...".to_owned());
    }
    named.join(" ")
}

/// M6.822: the subtitles with characters that no font of this computer has, which are boxes on the disc; M6.835: and
/// the menus with such characters.
fn check_characters(project: &Project, problems: &mut Vec<Problem>) {
    for menu in project.menus.values() {
        let characters = disccraft_menu::menu_characters_without_a_font(menu);
        if !characters.is_empty() {
            problems.push(warning(
                "menuCharacters",
                format!(
                    "menu {} has characters without a font: {}",
                    menu.id.0,
                    named(&characters)
                ),
            ));
        }
    }
    for missing in disccraft_dvd::streams::characters_without_a_font(project) {
        let place = if missing.track > 0 {
            format!(
                "subtitle track {}, {}",
                missing.track,
                disccraft_project::format_time(missing.start, &project.settings)
            )
        } else {
            format!("slide {}", missing.slide)
        };
        problems.push(warning(
            "subtitleCharacters",
            format!(
                "{} {} subtitles have characters without a font: {place}: {}",
                missing.kind,
                missing.id,
                named(&missing.characters)
            ),
        ));
    }
}

/// The subtitles of a Blu-ray timeline that follow the one before too closely (Encore's 字幕の間隔).
pub(crate) fn check_gaps(project: &Project, problems: &mut Vec<Problem>) {
    for gap in disccraft_dvd::streams::close_subtitles(project) {
        problems.push(warning(
            "subtitleSpacing",
            format!(
                "timeline {} subtitle gap of {} frame(s): subtitle track {}, {} to {}",
                gap.timeline,
                gap.frames,
                gap.track,
                disccraft_project::format_time(gap.span.0, &project.settings),
                disccraft_project::format_time(gap.span.1, &project.settings)
            ),
        ));
    }
}

/// A timeline whose video (used as it is) and audio together are over the DVD's limit.
fn rate_problem(rate: &TimelineRate) -> Option<Problem> {
    (rate.total() > TimelineRate::LIMIT).then(|| too_high(rate))
}

fn too_high(rate: &TimelineRate) -> Problem {
    warning(
        "timelineBitrateTooHigh",
        format!("timeline {} {}", rate.timeline, rate.problem()),
    )
}

#[cfg(test)]
mod tests {
    use super::{check_characters, rate_problem};
    use disccraft_dvd::TimelineRate;
    use disccraft_project::{Project, SubtitleCue, SubtitleTrack, Tick};

    /// M6.835: the characters of a menu that no font has are named once a menu; those of a hidden button are not.
    #[test]
    fn menu_characters_without_a_font_are_named() {
        use disccraft_project::Link;
        let mut project = Project::default();
        let menu = project.add_menu(None).unwrap();
        for label in ["\u{f0000}\u{f0000}", "\u{f0001}"] {
            project
                .add_button(menu, label.to_owned(), None, Link::NotSet)
                .unwrap();
        }
        let mut problems = Vec::new();
        check_characters(&project, &mut problems);
        assert_eq!(problems.len(), 1, "{problems:?}");
        let problem = problems.first().unwrap();
        assert_eq!(problem.code, "menuCharacters");
        assert!(
            problem.message.starts_with(&format!("menu {} has", menu.0))
                && problem
                    .message
                    .ends_with("\u{f0000} (U+F0000) \u{f0001} (U+F0001)"),
            "{}",
            problem.message
        );
        for button in &mut project.menus.get_mut(&menu).unwrap().buttons {
            button.hidden = true;
        }
        problems.clear();
        check_characters(&project, &mut problems);
        assert!(problems.is_empty(), "{problems:?}");
    }

    /// M6.822: characters that would be boxes on the disc are named once a track, with the first subtitle's time.
    #[test]
    fn characters_without_a_font_are_named() {
        let mut project = Project::default();
        let cue = |second: i64, text: &str| SubtitleCue {
            start: Tick(second * 254_016_000_000),
            end: Tick((second + 1) * 254_016_000_000),
            text: text.to_owned(),
            look: disccraft_project::CueLook::default(),
            image: None,
        };
        let asset = project
            .add_asset(std::path::Path::new("movie.srt"))
            .unwrap();
        // Private use characters, which no font has.
        project.assets.get_mut(&asset).unwrap().cues = Some(vec![
            cue(1, "ABC"),
            cue(4, "\u{f0000}A\u{f0001}"),
            cue(6, "<i>\u{f0000}</i>"),
        ]);
        let timeline = project.add_empty_timeline(None).unwrap();
        project
            .timeline_mut(timeline)
            .unwrap()
            .subtitles
            .push(SubtitleTrack {
                stream: 0,
                asset,
                language: "en".to_owned(),
                group: 0,
                spans: Vec::new(),
            });
        let mut problems = Vec::new();
        check_characters(&project, &mut problems);
        assert_eq!(problems.len(), 1);
        let problem = problems.first().unwrap();
        assert_eq!(problem.code, "subtitleCharacters");
        let (place, characters) = problem
            .message
            .split_once("without a font: ")
            .unwrap()
            .1
            .split_once(": ")
            .unwrap();
        // (A computer without any font lacks the letters too.)
        if cfg!(windows) {
            assert_eq!(characters, "\u{f0000} (U+F0000) \u{f0001} (U+F0001)");
            assert_eq!(place, "subtitle track 1, 00;00;04;00");
        }
    }

    /// Video and audio together over 9.8 Mbit/s are reported; at the limit they are not.
    #[test]
    fn a_rate_over_the_dvd_limit_is_reported() {
        let rate = |video, audio| TimelineRate {
            timeline: 7,
            video,
            audio,
            packed: audio,
        };
        assert!(rate_problem(&rate(8_000_000, 1_536_000)).is_none());
        assert!(rate_problem(&rate(9_608_000, 192_000)).is_none());
        let problem = rate_problem(&rate(9_000_000, 1_536_000));
        assert_eq!(
            problem.map(|problem| (problem.code, problem.message)),
            Some((
                "timelineBitrateTooHigh".to_owned(),
                "timeline 7 bit rate 10536000 exceeds 9800000 bits per second (video 9000000, audio 1536000)"
                    .to_owned()
            ))
        );
    }

    /// M6.1037: PCM whose packs leave a DVD's converted video next to nothing, as of eight channels, is reported; 5.1 is
    /// not, nor either beside no video to convert.
    #[test]
    fn sound_that_leaves_a_video_no_room_is_reported() {
        use disccraft_project::{AudioTrack, DiscKind};
        let dir = disccraft_test_support::TempDir::new("check-small-room").unwrap();
        let mut project = Project::default();
        let movie = project.add_asset(&dir.join("movie.mp4")).unwrap();
        let title = project.add_timeline(movie, None).unwrap();
        let mut reported = |channels: u16, kind| {
            // A second of it, 16 bits, 48 kHz.
            let block = channels * 2;
            let bytes = 48_000 * u32::from(block);
            let mut wav = [b"RIFF", &[0xFF; 4][..], b"WAVEfmt ", &[16, 0, 0, 0, 1, 0]].concat();
            wav.extend(channels.to_le_bytes());
            wav.extend(48_000_u32.to_le_bytes());
            wav.extend(bytes.to_le_bytes());
            wav.extend([block, 16].map(u16::to_le_bytes).as_flattened());
            wav.extend([b"data", &bytes.to_le_bytes()[..]].concat());
            wav.resize(wav.len() + bytes as usize, 0);
            let path = dir.join(format!("{channels}.wav"));
            std::fs::write(&path, wav).unwrap();
            let sound = project.add_asset(&path).unwrap();
            project.settings.kind = kind;
            project.timelines.get_mut(&title).unwrap().audio = vec![AudioTrack::of(sound)];
            let mut problems = Vec::new();
            super::check(&project, &mut problems);
            problems.retain(|problem| problem.code == "timelineBitrateTooHigh");
            problems.len()
        };
        assert_eq!(reported(6, DiscKind::Dvd), 0);
        assert_eq!(reported(8, DiscKind::Dvd), 1);
        assert_eq!(reported(8, DiscKind::BluRay), 0);
    }

    /// M6.909: a bit rate chosen for a clip of a Blu-ray that the stream has no room for beside the title's sound (5.1
    /// LPCM at 96 kHz and 24 bits) is reported with the most there is room for; the Project Check said nothing, and a
    /// long title's build stopped after the conversion.
    #[test]
    fn a_chosen_rate_over_the_blu_ray_stream_is_reported() {
        use disccraft_project::{AudioTrack, BdVideo, BlurayTranscode, DiscKind};
        let dir = disccraft_test_support::TempDir::new("check-chosen-rate").unwrap();
        let mut wav = [b"RIFF", &[0xFF; 4][..], b"WAVEfmt "].concat();
        wav.extend([40, 0, 0, 0, 0xFE, 0xFF, 6, 0]);
        wav.extend(
            [96_000_u32, 96_000 * 18]
                .map(u32::to_le_bytes)
                .as_flattened(),
        );
        wav.extend([18, 0, 24, 0, 22, 0, 24, 0, 0x3F, 0, 0, 0]);
        wav.extend([
            1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71,
        ]);
        wav.extend([b"data", &(96_000_u32 * 18).to_le_bytes()[..]].concat());
        wav.resize(wav.len() + 96_000 * 18, 0);
        std::fs::write(dir.join("sound.wav"), wav).unwrap();

        let mut project = Project::default();
        project.settings.kind = DiscKind::BluRay;
        project.settings.bd_video = BdVideo::Hd1080p23;
        let movie = project.add_asset(&dir.join("movie.mp4")).unwrap();
        let sound = project.add_asset(&dir.join("sound.wav")).unwrap();
        let title = project.add_timeline(movie, None).unwrap();
        let timeline = project.timelines.get_mut(&title).unwrap();
        timeline.audio.push(AudioTrack::of(sound));
        let mut reported = |kbps| {
            project.assets.get_mut(&movie).unwrap().bluray_transcode = Some(BlurayTranscode {
                kbps,
                max_kbps: 40_000,
                preset: String::new(),
                quality: disccraft_project::BEST_QUALITY,
                mode: disccraft_project::TranscodeMode::Vbr,
            });
            let mut problems = Vec::new();
            super::check(&project, &mut problems);
            problems.retain(|problem| problem.code == "timelineBitrateTooHigh");
            let messages = problems.into_iter().map(|problem| problem.message);
            messages.collect::<Vec<_>>()
        };
        assert_eq!(reported(31_000), Vec::<String>::new());
        assert_eq!(
            reported(40_000),
            [format!(
                "timeline {} may not send \"movie\" in time: its bit rate of 40000 kbit/s was chosen, and beside 13824 kbit/s \
                 of sound a Blu-ray's stream has room for 31618 kbit/s; the build stops if the video takes that much",
                title.0
            )]
        );
    }
}
