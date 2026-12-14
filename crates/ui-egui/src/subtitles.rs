//! 字幕ファイル: タイムライン ▸ 字幕を読み込み… / 字幕を書き出し、タイムラインの字幕トラックの字幕の表示、
//! モニターに今の字幕を重ねる。読み込みは engine の `subtitle.cues`（SRT、WebVTT、タイムコード付きテキスト。
//! UTF-8 / UTF-16 / Shift_JIS）。

use std::path::Path;
use std::sync::Arc;

use crate::DiscCraftApp;
use crate::i18n::{tl, tlf};
use crate::track_dialog::TrackKind;

use crate::file_dialogs::{Then, ask};
use craft_dialogs::FileDialog;
use disccraft_project::{AssetId, SubtitleColorSet, Tick, TimelineId};
use serde_json::{Value, json};

/// Whose subtitles are kept ([`DiscCraftApp::subtitle_cache`]): a file's at its own times, or a timeline's track's at
/// their times on the timeline (M6.820: a trim or a move of its clips moves them).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CueSource {
    File(AssetId),
    Track(TimelineId, usize),
}

/// 1 つの字幕（秒）。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SubtitleCue {
    /// Its number among the file's (what the commands take): a timeline does not show the ones cut out of it.
    pub(crate) number: usize,
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) text: String,
    /// The subtitle's own colour group, stroke and place.
    pub(crate) look: disccraft_project::CueLook,
    /// The picture it shows instead of text (an image script's subtitle).
    pub(crate) image: Option<disccraft_project::CueImage>,
}

/// What a subtitle track shows over a picture: the subtitles that decide it, the moment, and their colours.
#[derive(Clone, Debug)]
pub(crate) struct ShownSubtitle {
    /// The subtitles shown then and those that they moved clear of (`disccraft_build::cues_drawn_at`).
    pub(crate) cues: Vec<disccraft_menu::subtitle::Cue>,
    /// When: the last time that a subtitle of the track appeared or went, as the picture stays until the next.
    pub(crate) at: Tick,
    pub(crate) colors: SubtitleColorSet,
    /// The colour group (from 0) of the subtitles that have none of their own.
    pub(crate) group: u8,
    /// Its text can be changed: a picture subtitle has none (as in Encore).
    pub(crate) editable: bool,
    /// A picture of a disc's own (M6.830: a `.sup`'s or a VobSub's), shown instead of `cues`.
    pub(crate) picture: Option<crate::picture_subtitles::ShownPicture>,
}

impl ShownSubtitle {
    /// A picture of a track of a disc's own subtitle pictures.
    pub(crate) fn of_picture(picture: crate::picture_subtitles::ShownPicture) -> Self {
        Self {
            cues: Vec::new(),
            at: Tick(0),
            colors: SubtitleColorSet::default(),
            group: 0,
            editable: false,
            picture: Some(picture),
        }
    }

    /// What a track of `cues` shows at `seconds`; `None` when no subtitle is shown then.
    pub(crate) fn at(
        cues: &[SubtitleCue],
        seconds: f64,
        (colors, group): (SubtitleColorSet, u8),
    ) -> Option<Self> {
        let editable = cue_at(cues, seconds)?.image.is_none();
        let times: Vec<(Tick, Tick)> = cues
            .iter()
            .map(|cue| (tick(cue.start), tick(cue.end)))
            .collect();
        let now = tick(seconds);
        let at = times
            .iter()
            .flat_map(|(start, end)| [*start, *end])
            .filter(|time| *time <= now)
            .max()?;
        let cues = disccraft_build::cues_drawn_at(&times, at)
            .into_iter()
            .filter_map(|index| {
                let (cue, (start, end)) = (cues.get(index)?, times.get(index)?);
                Some(disccraft_menu::subtitle::Cue {
                    start: *start,
                    end: *end,
                    text: cue.text.clone(),
                    look: cue.look,
                    image: cue.image.clone(),
                })
            })
            .collect();
        Some(Self {
            cues,
            at,
            colors,
            group,
            editable,
            picture: None,
        })
    }
}

/// The time `seconds` after the start.
fn tick(seconds: f64) -> Tick {
    Tick(crate::timeline_view::seconds_to_ticks(seconds))
}

/// A subtitle clip's name on the timeline: its first line, or a picture subtitle's file name.
pub(crate) fn cue_label(cue: &SubtitleCue) -> String {
    match &cue.image {
        Some(image) => Path::new(&image.path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        None => cue.text.lines().next().unwrap_or_default().to_owned(),
    }
}

/// A subtitle's look from a `subtitle.cues` entry (`group` counts from 1 there).
pub(crate) fn parse_look(cue: &Value) -> disccraft_project::CueLook {
    let small = |key: &str| {
        cue.get(key)
            .and_then(Value::as_u64)
            .and_then(|value| u8::try_from(value).ok())
    };
    disccraft_project::CueLook {
        group: small("group").and_then(|group| group.checked_sub(1)),
        stroke: cue
            .get("stroke")
            .and_then(Value::as_str)
            .and_then(disccraft_project::SlideStroke::parse),
        align: small("align"),
        justify: cue
            .get("justify")
            .and_then(Value::as_str)
            .and_then(disccraft_project::SubtitleJustify::parse),
    }
}

/// 字幕ファイルの名前の最後の部分が言語コードなら取り出す（`movie.en.srt` → `en`）。M6.1000: 地域の付いたもの
/// （`movie.pt-BR.srt`）と、種類の言葉が続くもの（`movie.en.forced.srt`）も。
pub(crate) fn language_from_name(path: &Path) -> Option<String> {
    let mut parts = path.file_stem()?.to_str()?.split('.');
    // The first part is the film's name.
    let _ = parts.next()?;
    let last = parts.rfind(|part| {
        !["forced", "sdh", "cc", "hi"].contains(&part.to_ascii_lowercase().as_str())
    })?;
    let code = last.split(['-', '_']).next()?;
    (code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()))
        .then(|| code.to_ascii_lowercase())
}

/// `cues` のうち `seconds` に出ている字幕。
pub(crate) fn cue_at(cues: &[SubtitleCue], seconds: f64) -> Option<&SubtitleCue> {
    cues.iter()
        .find(|cue| cue.start <= seconds && seconds < cue.end)
}

impl DiscCraftApp {
    /// 字幕アセットの字幕（読んだものを覚えておく。読めなかったときは空）。
    pub(crate) fn subtitle_cues(&mut self, asset: AssetId) -> Arc<Vec<SubtitleCue>> {
        self.cues_of(CueSource::File(asset), json!({ "asset": asset.0 }))
    }

    /// The subtitles that track `track` of `timeline` shows, at their times there (none for no such track).
    pub(crate) fn track_cues(
        &mut self,
        timeline: TimelineId,
        track: usize,
    ) -> Arc<Vec<SubtitleCue>> {
        let source = CueSource::Track(timeline, track);
        // M6.830: a disc's own pictures have no text to list (asking for it filled the status bar with an error).
        if !self.subtitle_cache.contains_key(&source)
            && let Some(path) = self.picture_track_path(timeline, track)
        {
            self.look_at_picture_file(&path);
            self.subtitle_cache.insert(source, Arc::default());
        }
        match self.track_params(timeline, track) {
            Some(params) => self.cues_of(source, params),
            None => Arc::default(),
        }
    }

    /// The parameters that name subtitle track `track` of `timeline` to the subtitle commands: its asset, and that the
    /// times are the timeline's.
    pub(crate) fn track_params(&self, timeline: TimelineId, track: usize) -> Option<Value> {
        let asset = self
            .session
            .project
            .timeline(timeline)?
            .subtitles
            .get(track)?
            .asset;
        Some(json!({ "asset": asset.0, "timeline": timeline.0, "track": track }))
    }

    /// Runs the subtitle command `id` on track `track` of `timeline` with `extra` parameters.
    pub(crate) fn run_track_command(
        &mut self,
        id: &str,
        (timeline, track): (TimelineId, usize),
        extra: &Value,
    ) -> Option<Value> {
        let mut params = self.track_params(timeline, track)?;
        if let (Some(map), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
            map.extend(extra.clone());
        }
        self.run_command(id, params)
    }

    fn cues_of(&mut self, source: CueSource, params: Value) -> Arc<Vec<SubtitleCue>> {
        if let Some(cues) = self.subtitle_cache.get(&source) {
            return Arc::clone(cues);
        }
        // 読めなくても毎フレーム読み直さないように、空を覚える。理由はステータスに残る。
        let cues = self
            .run_query("subtitle.cues", params)
            .and_then(|value| value.get("cues").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|cue| {
                Some(SubtitleCue {
                    number: usize::try_from(cue.get("cue")?.as_u64()?).ok()?,
                    start: cue.get("start")?.as_f64()?,
                    end: cue.get("end")?.as_f64()?,
                    text: cue.get("text")?.as_str()?.to_owned(),
                    look: parse_look(cue),
                    image: cue
                        .get("image")
                        .filter(|image| !image.is_null())
                        .and_then(|image| serde_json::from_value(image.clone()).ok()),
                })
            })
            .collect();
        let cues = Arc::new(cues);
        self.subtitle_cache.insert(source, Arc::clone(&cues));
        cues
    }

    /// タイムラインの字幕トラックの字幕を読んでおく（タイムラインビューアが描く前に）。
    pub(crate) fn load_timeline_cues(&mut self, timeline: TimelineId) {
        let tracks = self
            .session
            .project
            .timeline(timeline)
            .map_or(0, |timeline| timeline.subtitles.len());
        for track in 0..tracks {
            let _ = self.track_cues(timeline, track);
        }
    }

    /// 読んである字幕（なければ `None`）。
    pub(crate) fn cached_cues(
        &self,
        timeline: TimelineId,
        track: usize,
    ) -> Option<Arc<Vec<SubtitleCue>>> {
        self.subtitle_cache
            .get(&CueSource::Track(timeline, track))
            .map(Arc::clone)
    }

    /// モニターに重ねる字幕: タイムラインの、モニターに出す字幕トラックの `seconds` に出ているもの。
    pub(crate) fn monitor_subtitle(
        &mut self,
        timeline: TimelineId,
        seconds: f64,
    ) -> Option<ShownSubtitle> {
        let track = self.shown_subtitle(timeline)?;
        self.track_subtitle(timeline, track, seconds)
    }

    /// What subtitle track `track` of `timeline` shows at `seconds`, in the timeline's colours.
    pub(crate) fn track_subtitle(
        &mut self,
        timeline: TimelineId,
        track: usize,
        seconds: f64,
    ) -> Option<ShownSubtitle> {
        let cues = self.track_cues(timeline, track);
        if let Some(path) = self.picture_track_path(timeline, track) {
            return self.picture_subtitle((timeline, track), &path, seconds);
        }
        let found = self.session.project.timeline(timeline)?;
        let group = found.subtitles.get(track)?.group;
        let colors = found.subtitle_colors.unwrap_or_default();
        ShownSubtitle::at(&cues, seconds, (colors, group))
    }

    /// Draws `shown` over `frame` (the whole picture; drawing is cut to `clip`) as the disc shows it (M6.821): the
    /// same letters in the same place, broken into the same lines. Returns where it is drawn.
    pub(crate) fn draw_shown_subtitle(
        &mut self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        (frame, clip): (egui::Rect, egui::Rect),
        shown: &ShownSubtitle,
    ) -> egui::Rect {
        let (width, height) = self.subtitle_frame();
        let scale = egui::vec2(
            frame.width() / f32::from(width.max(1)),
            frame.height() / f32::from(height.max(1)),
        );
        // An HD frame in a small Monitor: several of its pixels to one of the screen's.
        let shrink = (1.0 / (scale.x * ctx.pixels_per_point()).max(0.01)).floor() as usize;
        let Some((texture, [x, y, w, h])) =
            self.subtitle_texture(ctx, shown, (width, height), shrink.clamp(1, 16))
        else {
            return egui::Rect::NOTHING;
        };
        let at = egui::Rect::from_min_size(
            frame.min + egui::vec2(x * scale.x, y * scale.y),
            egui::vec2(w * scale.x, h * scale.y),
        );
        painter.with_clip_rect(clip).image(
            texture.id(),
            at,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            crate::theme::NO_TINT,
        );
        at
    }

    /// The frame a disc title's subtitles are drawn for: a Blu-ray's HD frame, else the SD frame.
    pub(crate) fn subtitle_frame(&self) -> (u16, u16) {
        let settings = &self.session.project.settings;
        match crate::preview_playback::disc_hd(settings) {
            Some((width, height, _, _)) => (
                u16::try_from(width).unwrap_or(1920),
                u16::try_from(height).unwrap_or(1080),
            ),
            None if settings.standard == disccraft_project::VideoStandard::Pal => (720, 576),
            None => (720, 480),
        }
    }

    /// The picture of `shown` on a disc whose frame is `size` pixels, as a texture with `shrink` of them to one each
    /// way, and where it stands in the frame (x, y, width, height in the frame's pixels). Kept while it is shown;
    /// `None` (also kept) when there is nothing to show or it cannot be drawn, with the reason in the status line.
    fn subtitle_texture(
        &mut self,
        ctx: &egui::Context,
        shown: &ShownSubtitle,
        size: (u16, u16),
        shrink: usize,
    ) -> Option<(egui::TextureHandle, [f32; 4])> {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        format!("{shown:?} {size:?} {shrink}").hash(&mut hasher);
        let key = hasher.finish();
        if let Some(found) = self.drawn_subtitles.get(&key) {
            return found.clone();
        }
        // A handful of pictures are on screen at a time; the rest are drawn again when they come back.
        if self.drawn_subtitles.len() >= 64 {
            self.drawn_subtitles.clear();
        }
        let colors = (&shown.colors, shown.group);
        let drawn = match &shown.picture {
            Some(picture) => Ok(picture.track.picture(picture.number).map(|found| {
                let dots = found
                    .rgba
                    .iter()
                    .map(|[r, g, b, a]| crate::theme::rgba_unmultiplied(*r, *g, *b, *a).to_array());
                let shown = shrunk(dots, (found.width, found.height), shrink);
                ([found.x, found.y], shown)
            })),
            None => disccraft_build::subtitle_picture(&shown.cues, shown.at, colors, size).map(
                |found| {
                    found.map(|(bitmap, colors)| {
                        ([bitmap.x, bitmap.y], in_colors(&bitmap, &colors, shrink))
                    })
                },
            ),
        };
        let made = match drawn {
            Ok(Some(([x, y], picture))) => {
                let covered = |dots: usize| (dots * shrink) as f32;
                let area = [
                    f32::from(x),
                    f32::from(y),
                    covered(picture.width()),
                    covered(picture.height()),
                ];
                let texture = ctx.load_texture(
                    format!("subtitle-{key:016x}"),
                    picture,
                    egui::TextureOptions::LINEAR,
                );
                Some((texture, area))
            }
            Ok(None) => None,
            Err(error) => {
                self.status = error.to_string();
                None
            }
        };
        self.drawn_subtitles.insert(key, made.clone());
        made
    }

    /// モニターに出す字幕トラック（なければ `None`）。
    pub(crate) fn shown_subtitle(&self, timeline: TimelineId) -> Option<usize> {
        let count = self
            .session
            .project
            .timeline(timeline)
            .map_or(0, |timeline| timeline.subtitles.len());
        shown_track(self.shown_subtitles.get(&timeline).copied(), count)
    }

    /// 字幕トラックの見出しの切り替え（Encore と同じ）: 押したトラックをモニターに出し、出ているトラックなら消す。
    pub(crate) fn toggle_shown_subtitle(&mut self, timeline: TimelineId, track: usize) {
        let shown = toggled(self.shown_subtitle(timeline), track);
        let _ = self.shown_subtitles.insert(timeline, shown);
    }

    /// タイムライン ▸ 字幕を読み込み…: ファイルを選んでアセットにし、字幕トラックの追加ダイアログを開く。
    pub(crate) fn import_subtitles(&mut self) {
        let Some(timeline) = self.selected_timeline() else {
            self.status = tl!("Select a timeline first").to_string();
            return;
        };
        ask(
            FileDialog::open().filter(
                tl!("Subtitles"),
                &[
                    "srt", "vtt", "txt", "ass", "ssa", "scc", "mcc", "stl", "ttml", "dfxp", "smi",
                    "sami",
                ],
            ),
            Then::ImportSubtitles(timeline),
        );
    }

    /// The subtitle file chosen for Timeline ▸ Import Subtitles ▸ Text Script… of `timeline`.
    pub(crate) fn import_subtitles_from(&mut self, timeline: TimelineId, path: &Path) {
        let imported = self.run_command("asset.import", crate::gui_params::import_asset(path));
        let Some(asset) = imported
            .and_then(|value| value.get("asset").and_then(Value::as_u64))
            .map(AssetId)
        else {
            return;
        };
        // 読めるか先に確かめる（読めなければ理由がステータスに出る）。
        self.subtitle_cache.remove(&CueSource::File(asset));
        let count = self.subtitle_cues(asset).len();
        if count == 0 {
            return;
        }
        // M6.1000: the subtitle language of the preferences, the disc's or the interface's, as any new track's (it was
        // Japanese whatever they were).
        let language = language_from_name(path)
            .unwrap_or_else(|| self.default_track_language(TrackKind::Subtitle));
        self.open_track_dialog_with(timeline, TrackKind::Subtitle, asset, language);
        self.status = tlf!("Read {n} subtitles", n = count);
    }

    /// タイムライン ▸ 字幕を書き出し ▸ トラック: SRT（UTF-8）で保存する。
    pub(crate) fn export_subtitles(&mut self, timeline: TimelineId, track: usize) {
        let name = self
            .session
            .project
            .timeline(timeline)
            .and_then(|timeline| timeline.subtitles.get(track))
            .and_then(|track| self.session.project.assets.get(&track.asset))
            .map(|asset| asset.name.clone())
            .unwrap_or_else(|| "subtitles".to_owned());
        ask(
            FileDialog::save()
                .filter("SRT", &["srt"])
                // Encore の「字幕の書き出し ▸ テキストスクリプト」と同じ形式（Encore に読み込める）。
                .filter(tl!("Text Script"), &["txt"])
                .file_name(format!("{name}.srt")),
            Then::ExportSubtitles(timeline, track),
        );
    }

    /// Writes the subtitles of the track, as its timeline shows them, to the file chosen for Export Subtitles.
    pub(crate) fn export_subtitles_to(&mut self, timeline: TimelineId, track: usize, path: &Path) {
        let target = path.to_string_lossy().into_owned();
        let Some(mut params) = self.track_params(timeline, track) else {
            return;
        };
        if let Some(map) = params.as_object_mut() {
            let _ = map.insert("path".to_owned(), json!(target));
        }
        if self.run_query("subtitle.exportSrt", params).is_some() {
            self.status = tlf!("Exported: {path}", path = target);
        }
    }
}

/// モニターに出すトラック: 選んだもの（`Some(None)` はなし）、選んでいなければ 1 本目。ないトラックは出さない。
fn shown_track(choice: Option<Option<usize>>, count: usize) -> Option<usize> {
    choice.unwrap_or(Some(0)).filter(|track| *track < count)
}

/// 見出しを押したあとのトラック: 出ているトラックなら消し、ほかはそのトラックに替える。
fn toggled(shown: Option<usize>, track: usize) -> Option<usize> {
    (shown != Some(track)).then_some(track)
}

#[cfg(test)]
mod tests {
    use super::{SubtitleCue, cue_at, language_from_name, shown_track, toggled};

    #[test]
    fn one_subtitle_track_or_none_is_shown() {
        // Nothing chosen: the first track, when there is one.
        assert_eq!(shown_track(None, 2), Some(0));
        assert_eq!(shown_track(None, 0), None);
        // A chosen track, or none at all; a track that is gone shows nothing.
        assert_eq!(shown_track(Some(Some(1)), 2), Some(1));
        assert_eq!(shown_track(Some(None), 2), None);
        assert_eq!(shown_track(Some(Some(2)), 2), None);
        // Clicking another track moves the display there; clicking the shown one turns it off.
        assert_eq!(toggled(Some(1), 0), Some(0));
        assert_eq!(toggled(Some(0), 0), None);
        assert_eq!(toggled(None, 1), Some(1));
    }
    use std::path::Path;

    #[test]
    fn language_comes_from_the_file_name() {
        assert_eq!(
            language_from_name(Path::new("movie.en.srt")),
            Some("en".to_owned())
        );
        assert_eq!(
            language_from_name(Path::new("movie.JA.vtt")),
            Some("ja".to_owned())
        );
        assert_eq!(language_from_name(Path::new("movie.srt")), None);
        assert_eq!(language_from_name(Path::new("movie.eng.srt")), None);
        // M6.1000: with a region, and with what kind of subtitles they are after it.
        let code = |name: &str| language_from_name(Path::new(name));
        assert_eq!(code("movie.pt-BR.srt").as_deref(), Some("pt"));
        assert_eq!(code("movie.en.forced.srt").as_deref(), Some("en"));
        assert_eq!(code("movie.2024.de.SDH.srt").as_deref(), Some("de"));
        assert_eq!(code("movie.forced.srt"), None);
        assert_eq!(code("My-Movie.srt"), None);
    }

    #[test]
    fn the_cue_on_screen_is_found() {
        let cues = vec![
            SubtitleCue {
                number: 0,
                start: 1.0,
                end: 2.0,
                text: "a".to_owned(),
                look: disccraft_project::CueLook::default(),
                image: None,
            },
            SubtitleCue {
                number: 1,
                start: 3.0,
                end: 4.0,
                text: "b".to_owned(),
                look: disccraft_project::CueLook::default(),
                image: None,
            },
        ];
        assert_eq!(cue_at(&cues, 1.5).map(|cue| cue.text.as_str()), Some("a"));
        assert_eq!(cue_at(&cues, 2.0), None);
        assert_eq!(cue_at(&cues, 3.0).map(|cue| cue.text.as_str()), Some("b"));
    }
}

/// A drawn subtitle in the colours of its pixel values, `shrink` x `shrink` of its pixels to a dot ([`shrunk`]).
fn in_colors(
    bitmap: &disccraft_menu::subtitle::CueBitmap,
    colors: &disccraft_build::CueColors,
    shrink: usize,
) -> egui::ColorImage {
    // Premultiplied, so that a transparent pixel has no colour to mix in.
    let [letters, stroke, edge] =
        colors.map(|[r, g, b, a]| crate::theme::rgba_unmultiplied(r, g, b, a).to_array());
    let color = |value: u8| match value {
        1 => letters,
        2 => stroke,
        3 => edge,
        _ => [0; 4],
    };
    let dots = bitmap.pixels.iter().map(|value| color(*value));
    shrunk(dots, (bitmap.width, bitmap.height), shrink)
}

/// A picture of `width` x `height` premultiplied `pixels`, each dot the mean of `shrink` x `shrink` of them (those past
/// its edges are transparent).
fn shrunk(
    pixels: impl Iterator<Item = [u8; 4]>,
    (width, height): (u16, u16),
    shrink: usize,
) -> egui::ColorImage {
    let shrink = shrink.max(1);
    let columns = usize::from(width).max(1);
    let size = [
        columns.div_ceil(shrink),
        usize::from(height).div_ceil(shrink),
    ];
    let mut sums = vec![[0u32; 4]; size[0] * size[1]];
    for (at, pixel) in pixels.enumerate() {
        let (line, column) = (at / columns, at % columns);
        let Some(sum) = sums.get_mut(line / shrink * size[0] + column / shrink) else {
            continue;
        };
        for (to, part) in sum.iter_mut().zip(pixel) {
            *to += u32::from(part);
        }
    }
    let count = u32::try_from(shrink * shrink).unwrap_or(u32::MAX);
    let mean = |sum: u32| u8::try_from((sum + count / 2) / count).unwrap_or(255);
    let pixels = sums
        .into_iter()
        .map(|[r, g, b, a]| crate::theme::rgba_premultiplied(mean(r), mean(g), mean(b), mean(a)))
        .collect();
    egui::ColorImage::new(size, pixels)
}

#[cfg(test)]
mod window_tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic
    )]
    use super::ShownSubtitle;
    use crate::i18n::tlf;
    use crate::ui_test::Window;
    use craft_dialogs::{Answer, Request};
    use disccraft_project::{AssetId, SubtitleColor, SubtitleColorSet, SubtitleGroup};
    use serde_json::{Value, json};

    /// Red letters with a green outline, fully opaque.
    fn red_and_green() -> SubtitleGroup {
        SubtitleGroup {
            fill: SubtitleColor {
                rgb: [255, 0, 0],
                opacity: 100,
            },
            stroke: SubtitleColor {
                rgb: [0, 255, 0],
                opacity: 100,
            },
            antialias: None,
        }
    }

    /// M6.641: a picture subtitle (an image script's) is drawn over the picture as the disc shows it: the picture's
    /// fill and outline colours in the colour group's, the rest transparent, at its place in the frame (scaled with
    /// the frame) and two rows high at least (a disc's subtitle is an even number of rows); drawn once and kept, and
    /// a picture that cannot be read draws nothing and says why.
    #[test]
    fn a_picture_subtitle_is_drawn_in_its_groups_colours() {
        let dir = disccraft_test_support::TempDir::new("image-subtitle").unwrap();
        // 4 x 2: the top row and the first pixel of the bottom one the background (blue), then two pixels of fill
        // (white) and one of outline (black).
        {
            let file = std::fs::File::create(dir.join("one.png")).unwrap();
            let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 4, 2);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[
                    0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 255, //
                    0, 0, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0,
                ])
                .unwrap();
        }
        let fab = dir.join("fab.txt");
        std::fs::write(&fab, "one.png 00;00;01;00 00;00;02;00 0 400 720 470\r\n").unwrap();
        let mut window = Window::new();
        let imported = window.run(
            "subtitle.importImageScript",
            json!({ "path": fab, "fab": true, "folder": dir.path() }),
        );
        let asset = AssetId(imported["asset"].as_u64().unwrap());
        let cues = window.app.subtitle_cues(asset);
        assert!(cues[0].image.is_some(), "a picture subtitle");
        let colors = SubtitleColorSet {
            groups: [red_and_green(); 3],
        };
        let shown = ShownSubtitle::at(&cues, 1.5, (colors, 0)).unwrap();
        assert!(!shown.editable);
        // The SD frame (720 x 480) drawn twice as large.
        let frame = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(1440.0, 960.0));
        let draw = |window: &mut Window, shown: &ShownSubtitle| {
            let app = &mut window.app;
            let mut at = egui::Rect::NOTHING;
            let mut output = window.ctx.run_ui(egui::RawInput::default(), |ui| {
                let painter = ui.painter().clone();
                at = app.draw_shown_subtitle(ui.ctx(), &painter, (frame, frame), shown);
            });
            let made = output.textures_delta.set.clone();
            // Taken here (egui asks every delta to be handled).
            output.textures_delta.clear();
            (at, made)
        };
        let (at, made) = draw(&mut window, &shown);
        // From (1, 401), three wide; one row of the picture and a transparent one under it.
        let expected = egui::Rect::from_min_size(egui::pos2(12.0, 822.0), egui::vec2(6.0, 4.0));
        assert!(
            (at.min - expected.min).length() < 1e-3 && (at.max - expected.max).length() < 1e-3,
            "{at:?}"
        );
        let pictures: Vec<&egui::epaint::ImageDelta> = made
            .values()
            .flat_map(|deltas| deltas.iter())
            .filter(|delta| delta.image.size() == [3, 2])
            .collect();
        assert_eq!(pictures.len(), 1, "one picture made");
        let egui::ImageData::Color(picture) = &pictures[0].image;
        let (fill, stroke) = (
            crate::monitor::subtitle_color(red_and_green().fill),
            crate::monitor::subtitle_color(red_and_green().stroke),
        );
        let clear = egui::Color32::TRANSPARENT;
        assert_eq!(picture.pixels, [fill, fill, stroke, clear, clear, clear]);
        // Drawn again from what was kept.
        let (again, made) = draw(&mut window, &shown);
        assert_eq!(again, at);
        assert!(
            made.values()
                .flat_map(|deltas| deltas.iter())
                .all(|delta| delta.image.size() != [3, 2])
        );
        assert_eq!(window.app.drawn_subtitles.len(), 1);

        // A picture that is gone: nothing drawn, and the reason in the status line.
        let mut missing = shown;
        missing.cues[0].image.as_mut().unwrap().path =
            dir.join("gone.png").to_string_lossy().into_owned();
        let (nothing, _) = draw(&mut window, &missing);
        assert_eq!(nothing, egui::Rect::NOTHING);
        assert!(
            window.app.status.contains("gone.png"),
            "{}",
            window.app.status
        );
    }

    /// M6.820: the subtitles of a track that a trim moved are shown, and changed, at the timeline's times.
    #[test]
    fn a_moved_tracks_subtitles_are_shown_and_changed_where_they_are() {
        let dir = disccraft_test_support::TempDir::new("moved-subtitles").unwrap();
        let source = dir.join("movie.srt");
        std::fs::write(
            &source,
            "1\n00:00:01,000 --> 00:00:02,000\nCut\n\n2\n00:00:08,000 --> 00:00:09,000\nStays\n",
        )
        .unwrap();
        let mut window = Window::new();
        let asset = AssetId(
            window.run("asset.import", json!({ "path": source }))["asset"]
                .as_u64()
                .unwrap(),
        );
        let timeline = window.app.session.project.add_empty_timeline(None).unwrap();
        window.run(
            "timeline.addSubtitleTrack",
            json!({ "timeline": timeline.0, "asset": asset.0 }),
        );
        let second = 254_016_000_000;
        let found = window.app.session.project.timelines.get_mut(&timeline);
        found.unwrap().subtitles[0].spans = vec![disccraft_project::SubtitleSpan {
            start: disccraft_project::Tick(5 * second),
            end: None,
            offset: disccraft_project::Tick(-5 * second),
        }];
        let cues = window.app.track_cues(timeline, 0);
        assert_eq!(cues.len(), 1);
        assert_eq!((cues[0].number, cues[0].start, cues[0].end), (1, 3.0, 4.0));
        assert!(window.app.monitor_subtitle(timeline, 1.5).is_none());
        assert!(window.app.monitor_subtitle(timeline, 3.5).is_some());
        window.app.edit_shown_subtitle(timeline, 3.5);
        window.app.subtitle_edit.as_mut().unwrap().text = "Changed".to_owned();
        window.app.finish_subtitle_edit();
        assert_eq!(window.app.track_cues(timeline, 0)[0].text, "Changed");
        // The file's own subtitles, at its own times.
        let file = window.app.subtitle_cues(asset);
        assert_eq!((file[0].text.as_str(), file[0].start), ("Cut", 1.0));
        assert_eq!((file[1].text.as_str(), file[1].start), ("Changed", 8.0));
    }

    /// M6.821: text subtitles are drawn over the picture as the disc draws them: a long line broken, two at once
    /// together, in their groups' colours, at their place in the frame.
    #[test]
    fn a_text_subtitle_is_drawn_as_on_the_disc() {
        let cue = |number: usize, start: f64, end: f64, text: &str| super::SubtitleCue {
            number,
            start,
            end,
            text: text.to_owned(),
            look: disccraft_project::CueLook::default(),
            image: None,
        };
        let cues = [
            cue(
                0,
                1.0,
                5.0,
                "A line much longer than the title-safe area, which the disc breaks into two lines",
            ),
            cue(1, 3.0, 6.0, "Together"),
            cue(2, 8.0, 9.0, "\u{200b}"),
        ];
        let colors = SubtitleColorSet {
            groups: [red_and_green(); 3],
        };
        let mut window = Window::new();
        let frame = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(720.0, 480.0));
        let draw = |window: &mut Window, seconds: f64, frame: egui::Rect| {
            let shown = ShownSubtitle::at(&cues, seconds, (colors, 0)).expect("a subtitle");
            let app = &mut window.app;
            let mut at = egui::Rect::NOTHING;
            let mut output = window.ctx.run_ui(egui::RawInput::default(), |ui| {
                let painter = ui.painter().clone();
                at = app.draw_shown_subtitle(ui.ctx(), &painter, (frame, frame), &shown);
            });
            output.textures_delta.clear();
            at
        };
        let one = draw(&mut window, 2.0, frame);
        let both = draw(&mut window, 4.0, frame);
        let last = draw(&mut window, 5.5, frame);
        // Two lines inside the title-safe area; the second subtitle above them, where it stays.
        assert!(
            one.width() <= 720.0 * 0.82 && one.height() > 40.0,
            "{one:?}"
        );
        assert!(both.max.y >= one.max.y && both.min.y < one.min.y - 10.0);
        assert_eq!(last.min.y, both.min.y);
        assert!(last.max.y <= one.min.y);
        assert!(ShownSubtitle::at(&cues, 0.5, (colors, 0)).is_none());
        assert!(ShownSubtitle::at(&cues, 6.0, (colors, 0)).is_none());
        // The same picture while nothing appears or goes; nothing for a subtitle with nothing to see.
        assert_eq!(window.app.drawn_subtitles.len(), 3);
        assert_eq!(draw(&mut window, 2.9, frame), one);
        assert_eq!(window.app.drawn_subtitles.len(), 3);
        assert_eq!(draw(&mut window, 8.5, frame), egui::Rect::NOTHING);
        // A picture a third as large: made of fewer dots, over the same part of it.
        let small = egui::Rect::from_min_size(frame.min, frame.size() / 3.0);
        let there = draw(&mut window, 2.0, small);
        assert!((there.min - one.min / 3.0).length() < 0.5, "{there:?}");
        assert!(
            (there.size() - one.size() / 3.0).length() < 2.0,
            "{there:?}"
        );
    }

    /// M6.821: a subtitle in fewer dots keeps its strokes: each dot is the mean of the pixels it stands for.
    #[test]
    fn fewer_dots_are_the_mean_of_the_pixels() {
        let bitmap = disccraft_menu::subtitle::CueBitmap {
            x: 0,
            y: 0,
            width: 3,
            height: 2,
            pixels: vec![1, 2, 1, 1, 2, 0],
        };
        let colors = [[200, 0, 0, 255], [0, 100, 0, 255], [9, 9, 9, 255]];
        let whole = super::in_colors(&bitmap, &colors, 1);
        assert_eq!(whole.size, [3, 2]);
        assert_eq!(whole.pixels[1].to_array(), [0, 100, 0, 255]);
        assert_eq!(whole.pixels[5].to_array(), [0, 0, 0, 0]);
        let half = super::in_colors(&bitmap, &colors, 2);
        assert_eq!(half.size, [2, 1]);
        assert_eq!(half.pixels[0].to_array(), [100, 50, 0, 255]);
        assert_eq!(half.pixels[1].to_array(), [50, 0, 0, 64]);
    }

    /// M6.641: Timeline ▸ Export Subtitles writes the track's subtitles as SRT where the save dialog says, and says
    /// so.
    #[test]
    fn subtitles_are_exported_where_the_dialog_says() {
        let dir = disccraft_test_support::TempDir::new("export-subtitles").unwrap();
        let source = dir.join("movie.en.srt");
        std::fs::write(
            &source,
            "1\n00:00:01,000 --> 00:00:02,500\nHello\n\n2\n00:00:03,000 --> 00:00:04,000\nAgain\n",
        )
        .unwrap();
        let mut window = Window::new();
        let imported = window.run("asset.import", json!({ "path": source }));
        let asset = AssetId(imported.get("asset").and_then(Value::as_u64).unwrap());
        let target = dir.join("out.srt");
        let answer = target.clone();
        window.answer_dialogs(move |request: &Request| match request {
            Request::File(_) => Answer::Saved {
                path: answer.clone(),
                filter: None,
            },
            Request::Message(_) => Answer::Cancelled,
        });
        let timeline = window.app.session.project.add_empty_timeline(None).unwrap();
        window.run(
            "timeline.addSubtitleTrack",
            json!({ "timeline": timeline.0, "asset": asset.0 }),
        );
        window.app.export_subtitles(timeline, 0);
        let _ = window.settle();
        let written = std::fs::read_to_string(&target).unwrap();
        assert!(
            written.contains("00:00:01,000 --> 00:00:02,500") && written.contains("Again"),
            "{written}"
        );
        assert_eq!(
            window.app.status,
            tlf!("Exported: {path}", path = target.to_string_lossy())
        );
    }
}
