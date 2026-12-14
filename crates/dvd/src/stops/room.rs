//! M6.1031: the titles of a Blu-ray with video that goes on the disc as it is and cannot be in a player's buffer in time
//! beside their sound. The disc was made all the same, and a player ran out of pictures there; Encore's build stops too.

use super::{BuildStop, StopItem};
use crate::prepare::{OverRoom, clips_over_room};
use disccraft_project::Project;

pub(super) fn check(project: &Project, stops: &mut Vec<BuildStop>) {
    let over = clips_over_room(project).into_iter();
    let over = over.filter(|clip| clip.over == OverRoom::AsItIs);
    stops.extend(over.map(|clip| BuildStop {
        code: "timelineBitrateTooHigh",
        item: StopItem::Timeline(clip.timeline),
        text: clip.problem(&project.settings),
    }));
}
