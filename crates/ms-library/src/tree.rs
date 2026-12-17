//! Walking the playables of a soundboard.

use ms_core::models::{BaseData, PlayableNode, SoundData, SoundboardData};
use uuid::Uuid;

/// Calls `visit` on every sound among the children, the sounds nested in groups included, in
/// display order. Stops at the first visit that fails.
pub(crate) fn for_each_sound_mut<E>(
    children: &mut [PlayableNode],
    visit: &mut dyn FnMut(&mut SoundData) -> Result<(), E>,
) -> Result<(), E> {
    for child in children {
        match child {
            PlayableNode::Sound(sound) => visit(sound)?,
            PlayableNode::Group(group) => for_each_sound_mut(&mut group.children, visit)?,
        }
    }
    Ok(())
}

/// Gives the soundboard and every playable in it a uuid of their own (`withFreshUuids`), as a
/// copy does that must not share a cycle with the original.
pub(crate) fn with_fresh_uuids(soundboard: &mut SoundboardData) {
    fn fresh(base: &mut BaseData) {
        base.uuid = Uuid::new_v4().to_string();
    }
    fresh(&mut soundboard.base);
    for_each_base_mut(&mut soundboard.children, &mut fresh);
}

fn for_each_base_mut(children: &mut [PlayableNode], visit: &mut dyn FnMut(&mut BaseData)) {
    for child in children {
        visit(child.base_mut());
        if let PlayableNode::Group(group) = child {
            for_each_base_mut(&mut group.children, visit);
        }
    }
}
