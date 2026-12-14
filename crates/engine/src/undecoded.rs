//! Sound DiscCraft has no decoder for (M6.962), refused where it is chosen: it would stop the build. The messages are in
//! English, as every command's; the window says them in its language ([`undecoded_message`]).

use disccraft_dvd::{DtsTrack, dts_of_track};
use disccraft_project::{AssetId, AssetKind, AudioTrack, Project};

/// The end of the message that sound of a file cannot be decoded.
const UNDECODED: &str = " sound, which DiscCraft cannot decode";
/// The end of the message that DTS and other sound cannot be on one track.
const MIXED: &str = " cannot be on this track: DTS sound goes on the disc as it is, and only clips of the same DTS can be on one track";

/// A message about sound that cannot be decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndecodedMessage {
    /// The file `name` has sound of this `kind` (DTS, Dolby TrueHD, ...), which is not decoded.
    Undecoded {
        /// The asset's name.
        name: String,
        /// What its sound is.
        kind: String,
    },
    /// `name` has DTS sound and the track has other sound, or the other way round: they cannot be on one track.
    Mixed {
        /// The asset's name.
        name: String,
    },
}

/// What a command's error `message` says when it is one of the two about sound that cannot be decoded.
#[must_use]
pub fn undecoded_message(message: &str) -> Option<UndecodedMessage> {
    let named = message.strip_prefix('"')?;
    if let Some(name) = named.strip_suffix(MIXED) {
        let name = name.strip_suffix('"')?.to_owned();
        return Some(UndecodedMessage::Mixed { name });
    }
    let (name, kind) = named.strip_suffix(UNDECODED)?.rsplit_once("\" has ")?;
    Some(UndecodedMessage::Undecoded {
        name: name.to_owned(),
        kind: kind.to_owned(),
    })
}

/// What to say of the file at `path` when it is sound that is not decoded and nothing else: a Dolby TrueHD (`.thd`) or an
/// MLP (`.mlp`) file. `None` for any other (a DTS file can be imported).
#[must_use]
pub fn undecoded_file_message(path: &std::path::Path) -> Option<UndecodedMessage> {
    if AssetKind::of_file(path) != AssetKind::Other {
        return None;
    }
    let kind = disccraft_transcode::undecoded_file(path)?.to_owned();
    let name = path.file_name()?.to_string_lossy().into_owned();
    Some(UndecodedMessage::Undecoded { name, kind })
}

/// Refuses the sound stream `stream` of `asset` where it has to be decoded (a menu's sound, a slideshow's, a track's)
/// and cannot be.
pub(crate) fn refuse_undecoded(
    project: &Project,
    asset: AssetId,
    stream: usize,
) -> Result<(), String> {
    let Some(found) = project.assets.get(&asset) else {
        return Ok(());
    };
    match disccraft_transcode::undecoded_sound(&found.media_file(), stream) {
        Some(kind) => Err(format!("\"{}\" has {kind}{UNDECODED}", found.name)),
        None => Ok(()),
    }
}

/// Refuses to import the file at `path` when it is sound that is not decoded and nothing else.
pub(crate) fn refuse_file(path: &std::path::Path) -> Result<(), String> {
    match undecoded_file_message(path) {
        Some(UndecodedMessage::Undecoded { name, kind }) => {
            Err(format!("\"{name}\" has {kind}{UNDECODED}"))
        }
        _ => Ok(()),
    }
}

/// [`refuse_undecoded`] for the clip of `asset` on the audio track `track` (which has it already): DTS goes on the disc as
/// it is (M6.1040: that of a video too), but not on one track with other sound.
pub(crate) fn refuse_undecoded_track(
    project: &Project,
    track: &AudioTrack,
    asset: AssetId,
) -> Result<(), String> {
    let Some(found) = project.assets.get(&asset) else {
        return Ok(());
    };
    match dts_of_track(project, track) {
        DtsTrack::All(_) => Ok(()),
        DtsTrack::Part => Err(format!("\"{}\"{MIXED}", found.name)),
        // (Why a DTS file cannot go on a disc, Project Check says.)
        DtsTrack::None
            if track.more.is_empty() && disccraft_transcode::is_dts_alone(&found.media_file()) =>
        {
            Ok(())
        }
        DtsTrack::None => refuse_undecoded(project, asset, track.stream as usize),
    }
}

/// Whether the audio track `track` has DTS, which goes on the disc as it is and is not decoded: it is not heard before
/// (M6.1040).
#[must_use]
pub fn is_dts_track(project: &Project, track: &AudioTrack) -> bool {
    dts_of_track(project, track) != DtsTrack::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_messages_are_read_back() {
        let undecoded = format!("\"a \" has b.mkv\" has Dolby TrueHD{UNDECODED}");
        assert_eq!(
            undecoded_message(&undecoded),
            Some(UndecodedMessage::Undecoded {
                name: "a \" has b.mkv".to_owned(),
                kind: "Dolby TrueHD".to_owned()
            })
        );
        assert_eq!(
            undecoded_message(&format!("\"a.dts\"{MIXED}")),
            Some(UndecodedMessage::Mixed {
                name: "a.dts".to_owned()
            })
        );
        assert_eq!(undecoded_message("asset 3 does not exist"), None);
    }
}
