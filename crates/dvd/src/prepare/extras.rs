//! What a project's menus and subtitles take on its disc (M6.930). The titles had been given the whole disc but for a 4
//! percent reserve: four 20-second menus with video behind them take 61 MB of a DVD, 150 MB of a Blu-ray in HD, and a
//! disc with more of them came out larger than its blank.

use std::path::Path;

use disccraft_project::{DiscKind, Menu, MenuBackground, Project, Timeline};

use super::asset_path;
use super::hd_budget::{MUX_OVERHEAD_PER_MILLE, hd_menu_kbps};
use crate::DvdError;
use crate::menus::DVD_BITRATE;
use crate::source::{SubtitleFile, subtitle_file};

/// A menu's sound: 48 kHz 16-bit stereo LPCM, bits a second.
const MENU_SOUND_BITRATE: f64 = 1_536_000.0;
/// What a still menu with a photo behind it takes (measured, with its buttons' pictures), bytes: on a DVD or a Blu-ray in
/// SD, and in HD.
const STILL_SD_BYTES: u64 = 200_000;
const STILL_HD_BYTES: u64 = 1_400_000;
/// What subtitles drawn from a text file take of the disc for each byte of the file (measured with two lines of Arial at
/// the usual size: 4 KB a subtitle on a DVD, 11 in SD and 30 in HD on a Blu-ray; 89 bytes of an SRT each).
const DRAWN_DVD: u64 = 46;
const DRAWN_BD_SD: u64 = 127;
const DRAWN_BD_HD: u64 = 338;
/// The packs a subtitle takes on a DVD (of these 4 KB, with some room for larger ones; M6.1037), which have to go at once.
const SUBTITLE_PACKS: u32 = 3;
/// A text file larger than this is no subtitle file that a disc could hold.
const MOST_TEXT_BYTES: u64 = 10_000_000;

/// What the menus and the subtitles take on the disc, bytes (multiplexed).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Extras {
    pub(crate) menu_bytes: u64,
    pub(crate) subtitle_bytes: u64,
}

impl Extras {
    /// What `project`'s take; `probe` gives a sound file's length (a file that cannot be read counts nothing: the project
    /// check names it).
    pub(crate) fn of(project: &Project, probe: &dyn Fn(&Path) -> Result<f64, DvdError>) -> Self {
        Self {
            menu_bytes: menu_bytes(project, probe),
            subtitle_bytes: subtitle_bytes(project),
        }
    }

    /// The bytes to take off what the titles may have of a disc of `capacity` bytes. The reserve holds the first half
    /// percent: the rates of a disc with still menus and a few subtitles, and so its transcodes, stay as they were.
    pub(crate) fn off_the_titles(self, capacity: u64) -> u64 {
        self.menu_bytes
            .saturating_add(self.subtitle_bytes)
            .saturating_sub(capacity / 200)
    }
}

/// Whether the disc's menus are in HD.
fn hd(project: &Project) -> bool {
    project.settings.kind == DiscKind::BluRay && project.settings.bd_video.hd().is_some()
}

fn menu_bytes(project: &Project, probe: &dyn Fn(&Path) -> Result<f64, DvdError>) -> u64 {
    // The later pages of a menu that a Blu-ray holds as one play over the first page's clip.
    let groups = project.composed_pages();
    let shared = |index: usize| {
        groups
            .iter()
            .any(|group| group.iter().skip(1).any(|page| *page == index))
    };
    let video_bitrate = if hd(project) {
        let mpeg2 = project.settings.bd_codec.mpeg2(project.settings.bd_video);
        f64::from(hd_menu_kbps(mpeg2).0) * 1000.0
    } else {
        f64::from(DVD_BITRATE.0)
    };
    let mut stills = 0_u64;
    let mut bits = 0.0_f64;
    for (_, menu) in project
        .menus
        .values()
        .enumerate()
        .filter(|(index, _)| !shared(*index))
    {
        if menu.is_motion() {
            let seconds = play_seconds(project, menu, probe);
            let sound = if menu.audio.is_some() {
                MENU_SOUND_BITRATE
            } else {
                0.0
            };
            bits += seconds * (video_bitrate + sound);
        } else {
            stills = stills.saturating_add(1);
        }
    }
    let still = if hd(project) {
        STILL_HD_BYTES
    } else {
        STILL_SD_BYTES
    };
    // `as` saturates; a menu is a few minutes at most.
    let moving = (bits / 8.0 * MUX_OVERHEAD_PER_MILLE / 1000.0).max(0.0) as u64;
    moving.saturating_add(stills.saturating_mul(still))
}

/// How long one play of a moving menu is, as the build makes it ([`crate::menus`]): its video's length or its duration,
/// else its sound's.
fn play_seconds(
    project: &Project,
    menu: &Menu,
    probe: &dyn Fn(&Path) -> Result<f64, DvdError>,
) -> f64 {
    if let Some(seconds) = menu.motion_seconds() {
        let most = match menu.background {
            MenuBackground::Video { .. } => u32::MAX,
            _ => disccraft_project::MAX_MENU_SECONDS,
        };
        return f64::from(seconds.min(most));
    }
    menu.audio
        .and_then(|id| asset_path(project, id).ok())
        .and_then(|path| probe(&path).ok())
        .filter(|seconds| seconds.is_finite())
        .map_or(0.0, |seconds| {
            seconds.clamp(1.0, f64::from(disccraft_project::MAX_MENU_AUDIO_SECONDS))
        })
}

/// The most packs of subtitles a DVD's `timeline` has to send at once: where all of its tracks have one (M6.1037).
pub(crate) fn subtitle_packs(timeline: &Timeline) -> u32 {
    let tracks = u32::try_from(timeline.subtitles.len()).unwrap_or(u32::MAX);
    tracks.saturating_mul(SUBTITLE_PACKS)
}

fn subtitle_bytes(project: &Project) -> u64 {
    let drawn = match project.settings.kind {
        DiscKind::Dvd => DRAWN_DVD,
        DiscKind::BluRay if hd(project) => DRAWN_BD_HD,
        DiscKind::BluRay => DRAWN_BD_SD,
    };
    let size = |path: &Path| std::fs::metadata(path).map_or(0, |metadata| metadata.len());
    let mut total = 0_u64;
    // A file of pictures counts as it is, once for the tracks of a timeline that are streams in it.
    for timeline in project.timelines.values() {
        let mut pictures = std::collections::BTreeSet::new();
        for track in &timeline.subtitles {
            let Ok(path) = asset_path(project, track.asset) else {
                continue;
            };
            let bytes = match subtitle_file(&path) {
                SubtitleFile::Text => {
                    let bytes = size(&path);
                    if bytes > MOST_TEXT_BYTES {
                        continue;
                    }
                    bytes.saturating_mul(drawn)
                }
                _ if !pictures.insert(track.asset) => continue,
                SubtitleFile::VobSub => size(&path.with_extension("sub")),
                SubtitleFile::Pgs => size(&path),
            };
            total = total.saturating_add(bytes);
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::path::Path;

    use disccraft_project::{
        Capacity, DiscKind, Link, MenuBackground, MenuId, Project, SubtitleTrack,
    };

    use super::super::{budget_with_probe, estimate_with_probe};
    use super::Extras;
    use crate::DvdError;

    /// Every file plays for two hours.
    fn probe(_path: &Path) -> Result<f64, DvdError> {
        Ok(7200.0)
    }

    /// A two-hour film on a disc of `kind`.
    fn film(kind: DiscKind) -> Result<Project, Box<dyn Error>> {
        let mut project = Project::default();
        project.settings.kind = kind;
        let asset = project.add_asset(Path::new("film.mp4"))?;
        let _ = project.add_timeline(asset, None)?;
        Ok(project)
    }

    /// A menu with 30 seconds of video behind it.
    fn moving(project: &mut Project) -> Result<MenuId, Box<dyn Error>> {
        let asset = project.add_asset(Path::new("loop.mp4"))?;
        let menu = project.add_menu(None)?;
        let _ = project.add_button(menu, "Play".to_owned(), None, Link::Stop)?;
        project.menu_mut(menu).ok_or("menu")?.background = MenuBackground::Video {
            asset,
            seconds: 30,
            layers: None,
        };
        Ok(menu)
    }

    /// M6.930: what moving menus take of the disc comes off the film's rate, and is in the estimate, which stays within
    /// the capacity: 20 of them take 470 MB, which the disc came out larger by. Still ones leave the rate alone.
    #[test]
    fn moving_menus_take_their_room_from_the_titles() -> Result<(), Box<dyn Error>> {
        for kind in [DiscKind::Dvd, DiscKind::BluRay] {
            let mut project = film(kind)?;
            project.settings.bd_video = disccraft_project::BdVideo::Sd;
            project.settings.capacity = Capacity::Dvd5;
            let plain = estimate_with_probe(&project, &probe)?;
            for _ in 0..4 {
                let _ = project.add_menu(None)?;
            }
            let stills = estimate_with_probe(&project, &probe)?;
            assert_eq!(stills.menu_bytes, 4 * 200_000);
            assert_eq!(stills.video_bitrate, plain.video_bitrate);
            for _ in 0..20 {
                let _ = moving(&mut project)?;
            }
            let estimate = estimate_with_probe(&project, &probe)?;
            assert!(
                (450_000_000..490_000_000).contains(&estimate.menu_bytes),
                "{estimate:?}"
            );
            assert!(
                estimate.video_bitrate + 400_000 < plain.video_bitrate,
                "{estimate:?}"
            );
            for found in [&plain, &stills, &estimate] {
                let share = found.estimated_bytes as f64 / found.capacity_bytes as f64;
                assert!((0.97..0.995).contains(&share), "{share} {found:?}");
            }
        }
        Ok(())
    }

    /// The same on a Blu-ray in HD, whose menus are coded at 15 Mbit/s; the pages of one menu play over one clip.
    #[test]
    fn hd_menus_take_their_room_from_the_titles() -> Result<(), Box<dyn Error>> {
        let mut project = film(DiscKind::BluRay)?;
        project.settings.bd_video = disccraft_project::BdVideo::Hd1080p23;
        project.settings.capacity = Capacity::Custom {
            bytes: 10_000_000_000,
        };
        let plain = estimate_with_probe(&project, &probe)?;
        let first = moving(&mut project)?;
        let one = Extras::of(&project, &probe).menu_bytes;
        // 30 s at 15 Mbit/s.
        assert!((56_000_000..60_000_000).contains(&one), "{one}");
        let page = project.add_menu_page(first)?;
        let _ = project.add_button(page, "Play".to_owned(), None, Link::Stop)?;
        assert_eq!(Extras::of(&project, &probe).menu_bytes, one);
        for _ in 0..19 {
            let _ = moving(&mut project)?;
        }
        let estimate = estimate_with_probe(&project, &probe)?;
        assert_eq!(estimate.menu_bytes, 20 * one);
        assert!(estimate.video_bitrate < plain.video_bitrate, "{estimate:?}");
        assert!(
            estimate.estimated_bytes < estimate.capacity_bytes,
            "{estimate:?}"
        );
        Ok(())
    }

    /// A still picture with sound plays as long as its sound (two minutes at most), or its duration.
    #[test]
    fn a_menu_with_sound_plays_as_long_as_its_sound() -> Result<(), Box<dyn Error>> {
        let mut project = film(DiscKind::Dvd)?;
        let music = project.add_asset(Path::new("music.wav"))?;
        let menu = project.add_menu(None)?;
        project.menu_mut(menu).ok_or("menu")?.audio = Some(music);
        let per_second = (6_000_000 + 1_536_000) * 104 / 100 / 8;
        let whole = Extras::of(&project, &probe).menu_bytes;
        assert!(whole.abs_diff(per_second * 120) < 1000, "{whole}");
        project.menu_mut(menu).ok_or("menu")?.duration_seconds = Some(20);
        let part = Extras::of(&project, &probe).menu_bytes;
        assert!(part.abs_diff(per_second * 20) < 1000, "{part}");
        Ok(())
    }

    /// M6.936: menus and ROM content a little larger leave the film's rate, and so its transcode, as it was; the disc has
    /// room for it all the same.
    #[test]
    fn small_changes_leave_the_rate_alone() -> Result<(), Box<dyn Error>> {
        let mut project = film(DiscKind::Dvd)?;
        project.settings.capacity = Capacity::Dvd5;
        let mut last = None;
        for _ in 0..4 {
            last = Some(moving(&mut project)?);
        }
        let menu = last.ok_or("menu")?;
        let seconds = |project: &mut Project, length: u32| -> Result<(), Box<dyn Error>> {
            let menu = project.menu_mut(menu).ok_or("menu")?;
            let MenuBackground::Video { seconds, .. } = &mut menu.background else {
                return Err("background".into());
            };
            *seconds = length;
            Ok(())
        };
        // (30 seconds are one step.)
        seconds(&mut project, 40)?;
        let before = budget_with_probe(&project, &probe)?.video_bitrate;
        seconds(&mut project, 43)?;
        assert_eq!(budget_with_probe(&project, &probe)?.video_bitrate, before);
        seconds(&mut project, 80)?;
        let long = estimate_with_probe(&project, &probe)?;
        assert!(long.video_bitrate < before, "{long:?}");
        assert!(long.estimated_bytes < long.capacity_bytes, "{long:?}");

        let dir = disccraft_test_support::TempDir::new("rom-room")?;
        let file = dir.path().join("notes.txt");
        let mut project = film(DiscKind::Dvd)?;
        project.settings.capacity = Capacity::Dvd5;
        project.settings.rom_content = Some(dir.path().to_string_lossy().into_owned());
        let mut rates = Vec::new();
        for bytes in [3_000_000, 3_100_000, 40_000_000] {
            std::fs::write(&file, vec![0; bytes])?;
            let found = estimate_with_probe(&project, &probe)?;
            assert!(found.estimated_bytes < found.capacity_bytes, "{found:?}");
            rates.push(found.video_bitrate);
        }
        assert!(
            matches!(rates[..], [first, second, third] if first == second && third < first),
            "{rates:?}"
        );
        Ok(())
    }

    /// The subtitles of a text file count about as large as they are drawn; a film with 32 languages of them leaves its
    /// video less of the disc.
    #[test]
    fn many_subtitles_take_their_room_too() -> Result<(), Box<dyn Error>> {
        let dir = disccraft_test_support::TempDir::new("subtitle-room")?;
        let path = dir.path().join("film.srt");
        // As large as a film's with 1500 subtitles.
        std::fs::write(&path, vec![b' '; 130_000])?;
        let mut project = film(DiscKind::Dvd)?;
        project.settings.capacity = Capacity::Dvd5;
        let asset = project.add_asset(&path)?;
        let rate_with = |project: &mut Project, tracks: usize| -> Result<u32, Box<dyn Error>> {
            let timeline = project.timelines.values_mut().next().ok_or("timeline")?;
            timeline.subtitles = vec![
                SubtitleTrack {
                    asset,
                    stream: 0,
                    language: String::new(),
                    group: 0,
                    spans: Vec::new(),
                };
                tracks
            ];
            Ok(budget_with_probe(project, &probe)?.video_bitrate)
        };
        let plain = rate_with(&mut project, 0)?;
        assert_eq!(rate_with(&mut project, 3)?, plain);
        let many = rate_with(&mut project, 32)?;
        assert!(
            Extras::of(&project, &probe)
                .subtitle_bytes
                .abs_diff(32 * 6_000_000)
                < 1_000_000
        );
        assert!(many + 150_000 < plain, "{many} {plain}");
        Ok(())
    }
}
