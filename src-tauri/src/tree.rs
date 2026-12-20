//! Finding one's way around the soundboards, which are trees without parent pointers.

use std::collections::HashSet;

use uuid::Uuid;

use ms_core::models::{PlayableNode, SoundboardData};

/// Where a playable is: the index of its soundboard, and the index of the child to take in
/// every container on the way down, starting with a direct child of the soundboard. A
/// soundboard itself is a place with nothing in its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub board: usize,
    pub path: Vec<usize>,
}

impl Place {
    /// The soundboard at `index`.
    pub fn soundboard(index: usize) -> Self {
        Self {
            board: index,
            path: Vec::new(),
        }
    }

    /// The place of the child at `index` in the container at this place.
    pub fn child(&self, index: usize) -> Self {
        Self {
            board: self.board,
            path: self
                .path
                .iter()
                .copied()
                .chain(std::iter::once(index))
                .collect(),
        }
    }

    /// The place of the container the playable at this place is in; `None` for a soundboard.
    pub fn parent(&self) -> Option<Self> {
        (!self.path.is_empty()).then(|| Self {
            board: self.board,
            path: self.path[..self.path.len() - 1].to_vec(),
        })
    }
}

/// The way down to the playable among the children of a container, appended to `path`.
fn find_in(children: &[PlayableNode], uuid: &str, path: &mut Vec<usize>) -> bool {
    for (index, child) in children.iter().enumerate() {
        if child.uuid() == uuid {
            path.push(index);
            return true;
        }
        if let PlayableNode::Group(group) = child {
            path.push(index);
            if find_in(&group.children, uuid, path) {
                return true;
            }
            path.pop();
        }
    }
    false
}

/// The playable with the uuid, among the children of the soundboards: the first one there is,
/// in the order of the list. A soundboard's own uuid is not among them.
pub fn find(soundboards: &[SoundboardData], uuid: &str) -> Option<Place> {
    soundboards
        .iter()
        .enumerate()
        .find_map(|(board, soundboard)| {
            let mut path = Vec::new();
            (find_in(&soundboard.children, uuid, &mut path) && !path.is_empty())
                .then_some(Place { board, path })
        })
}

/// The container with the uuid: a soundboard, or a group.
pub fn container(soundboards: &[SoundboardData], uuid: &str) -> Option<Place> {
    if let Some(board) = soundboards
        .iter()
        .position(|soundboard| soundboard.base.uuid == uuid)
    {
        return Some(Place::soundboard(board));
    }
    find(soundboards, uuid)
        .filter(|place| matches!(node(soundboards, place), Some(PlayableNode::Group(_))))
}

/// Whether `candidate` is `ancestor` itself or lies inside it, or in a group nested in it: a
/// soundboard is the ancestor of everything in it.
pub fn is_same_or_descendant(ancestor: &Place, candidate: &Place) -> bool {
    ancestor.board == candidate.board && candidate.path.starts_with(&ancestor.path)
}

/// The index of the soundboard the playable is in, however deep.
pub fn board_of(soundboards: &[SoundboardData], uuid: &str) -> Option<usize> {
    find(soundboards, uuid).map(|place| place.board)
}

/// The playable at the place.
pub fn node<'a>(soundboards: &'a [SoundboardData], place: &Place) -> Option<&'a PlayableNode> {
    if place.path.is_empty() {
        return None;
    }
    let mut node = soundboards
        .get(place.board)?
        .children
        .get(*place.path.first()?)?;
    for &step in place.path.iter().skip(1) {
        node = match node {
            PlayableNode::Group(group) => group.children.get(step)?,
            PlayableNode::Sound(_) => return None,
        };
    }
    Some(node)
}

/// The playable at the place, to change it.
pub fn node_mut<'a>(
    soundboards: &'a mut [SoundboardData],
    place: &Place,
) -> Option<&'a mut PlayableNode> {
    if place.path.is_empty() {
        return None;
    }
    let mut node = soundboards
        .get_mut(place.board)?
        .children
        .get_mut(*place.path.first()?)?;
    for &step in place.path.iter().skip(1) {
        node = match node {
            PlayableNode::Group(group) => group.children.get_mut(step)?,
            PlayableNode::Sound(_) => return None,
        };
    }
    Some(node)
}

/// The children of the container at the place, to read them.
pub fn children<'a>(
    place: &Place,
    soundboards: &'a [SoundboardData],
) -> Option<&'a [PlayableNode]> {
    let soundboard = soundboards.get(place.board)?;
    let Some(&first) = place.path.first() else {
        return Some(&soundboard.children);
    };
    let mut node = soundboard.children.get(first)?;
    for &step in place.path.iter().skip(1) {
        node = match node {
            PlayableNode::Group(group) => group.children.get(step)?,
            PlayableNode::Sound(_) => return None,
        };
    }
    match node {
        PlayableNode::Group(group) => Some(&group.children),
        PlayableNode::Sound(_) => None,
    }
}

/// The children of the container at the place: of a soundboard, or of a group.
pub fn children_mut<'a>(
    soundboards: &'a mut [SoundboardData],
    place: &Place,
) -> Option<&'a mut Vec<PlayableNode>> {
    let soundboard = soundboards.get_mut(place.board)?;
    let Some(&first) = place.path.first() else {
        return Some(&mut soundboard.children);
    };
    let mut node = soundboard.children.get_mut(first)?;
    for &step in place.path.iter().skip(1) {
        node = match node {
            PlayableNode::Group(group) => group.children.get_mut(step)?,
            PlayableNode::Sound(_) => return None,
        };
    }
    match node {
        PlayableNode::Group(group) => Some(&mut group.children),
        PlayableNode::Sound(_) => None,
    }
}

/// Takes the playable at the place out of its container.
pub fn take(soundboards: &mut [SoundboardData], place: &Place) -> Option<PlayableNode> {
    let index = *place.path.last()?;
    children_mut(soundboards, &place.parent()?)?
        .remove(index)
        .into()
}

/// Puts a playable in the container at the place, at `index`, or at the end when the index is
/// past it. Returns where it was put.
pub fn insert(
    soundboards: &mut [SoundboardData],
    place: &Place,
    index: usize,
    playable: PlayableNode,
) -> Option<usize> {
    let children = children_mut(soundboards, place)?;
    let index = index.min(children.len());
    children.insert(index, playable);
    Some(index)
}

/// A copy of a playable with a uuid of its own down to every sound, as a playable is copied:
/// the copy starts cycles of its own and shares no progress with the original. A sound that
/// keeps its file keeps its path.
pub fn fresh_copy(playable: &PlayableNode) -> PlayableNode {
    let mut copy = playable.clone();
    fresh_uuids(&mut copy);
    copy
}

fn fresh_uuids(playable: &mut PlayableNode) {
    playable.base_mut().uuid = Uuid::new_v4().to_string();
    // A copy must not take over the shortcut of its original.
    playable.base_mut().keys.clear();
    match playable {
        PlayableNode::Group(group) => {
            // A copy starts before its first launch.
            group.progress = None;
            for child in &mut group.children {
                fresh_uuids(child);
            }
        }
        PlayableNode::Sound(_) => {}
    }
}

/// Whether every playable in the soundboards has a uuid of its own. A uuid that is empty or
/// shared makes the library one that must not be saved: the first one found is named.
pub fn verify_unique_uuids(
    soundboards: &[SoundboardData],
) -> Result<(), ms_core::ports::CoreError> {
    fn collect<'a>(playable: &'a PlayableNode, uuids: &mut HashSet<&'a str>) -> Option<&'a str> {
        let uuid = playable.uuid();
        if uuid.is_empty() || !uuids.insert(uuid) {
            return Some(uuid);
        }
        match playable {
            PlayableNode::Sound(_) => None,
            // A group is found before its children, so the uuid named is the first duplicate.
            PlayableNode::Group(group) => group
                .children
                .iter()
                .filter_map(|child| collect(child, uuids))
                .next(),
        }
    }

    let mut uuids = HashSet::new();
    soundboards
        .iter()
        .flat_map(|soundboard| &soundboard.children)
        .filter_map(|playable| collect(playable, &mut uuids))
        .next()
        .map_or(Ok(()), |uuid| {
            Err(ms_core::ports::CoreError::Other(format!(
                "Duplicate or empty UUID: {uuid}"
            )))
        })
}

/// Whether the group has a playable sound, through its nested groups (`hasPlayableSounds`); a
/// sound has itself.
pub fn has_playable_sounds(playable: &PlayableNode) -> bool {
    match playable {
        PlayableNode::Sound(_) => true,
        PlayableNode::Group(group) => group.children.iter().any(has_playable_sounds),
    }
}

#[cfg(test)]
mod tests {
    use ms_core::models::{BaseData, GroupBusyPolicy, GroupData, GroupMode, SoundData};

    use super::*;

    /// The uuids of a playable and of everything nested in it.
    fn uuids_within(playable: &PlayableNode, uuids: &mut Vec<String>) {
        uuids.push(playable.uuid().to_owned());
        if let PlayableNode::Group(group) = playable {
            for child in &group.children {
                uuids_within(child, uuids);
            }
        }
    }

    /// Base data whose uuid is the given one.
    fn base(uuid: &str) -> BaseData {
        BaseData {
            uuid: uuid.to_owned(),
            name: uuid.to_owned(),
            volume: 1.0,
            keys: Vec::new(),
        }
    }

    fn sound(uuid: &str) -> PlayableNode {
        PlayableNode::Sound(SoundData {
            base: base(uuid),
            path: format!("C:/audio/{uuid}.mp3").into(),
        })
    }

    fn group(uuid: &str, children: Vec<PlayableNode>) -> PlayableNode {
        PlayableNode::Group(GroupData {
            base: base(uuid),
            children,
            mode: GroupMode::Sequence,
            busy_policy: GroupBusyPolicy::App,
            progress: None,
        })
    }

    fn library() -> Vec<SoundboardData> {
        vec![ms_library::storage::new_soundboard("First"), {
            let mut board = ms_library::storage::new_soundboard("Second");
            board.children = vec![
                sound("s1"),
                group("g1", vec![sound("s2"), group("g2", vec![sound("s3")])]),
            ];
            board
        }]
    }

    #[test]
    fn a_playable_is_found_however_deep_and_a_soundboard_is_not_among_them() {
        let library = library();
        let second = library[1].base.uuid.clone();
        assert_eq!(
            find(&library, "s3"),
            Some(Place {
                board: 1,
                path: vec![1, 1, 0]
            })
        );
        assert_eq!(
            find(&library, "g2"),
            Some(Place {
                board: 1,
                path: vec![1, 1]
            })
        );
        assert_eq!(find(&library, "missing"), None);
        assert_eq!(find(&library, &second), None);

        assert_eq!(container(&library, &second), Some(Place::soundboard(1)));
        assert_eq!(
            container(&library, "g1"),
            Some(Place {
                board: 1,
                path: vec![1]
            })
        );
        assert_eq!(container(&library, "s1"), None, "a sound holds nothing");
        assert_eq!(board_of(&library, "s3"), Some(1));
        assert_eq!(board_of(&library, "missing"), None);
    }

    #[test]
    fn playables_are_taken_out_and_put_back_in() {
        let mut library = library();
        let place = find(&library, "s2").unwrap();

        let taken = take(&mut library, &place).unwrap();
        assert_eq!(taken.uuid(), "s2");
        assert_eq!(node(&library, &place).map(PlayableNode::uuid), Some("g2"));

        assert!(insert(&mut library, &Place::soundboard(1), 500, taken).is_some());
        let second = library[1].children.len() - 1;
        assert_eq!(library[1].children[second].uuid(), "s2");
        assert!(take(
            &mut library,
            &Place {
                board: 9,
                path: vec![0]
            }
        )
        .is_none());
        assert!(take(&mut library, &Place::soundboard(0)).is_none());
    }

    #[test]
    fn a_copy_has_uuids_of_its_own_and_starts_over() {
        let original = group("g1", vec![sound("s1"), group("g2", vec![sound("s2")])]);
        let copy = fresh_copy(&original);

        let (mut before, mut after) = (Vec::new(), Vec::new());
        uuids_within(&original, &mut before);
        uuids_within(&copy, &mut after);
        assert_eq!(before.len(), after.len());
        assert!(before.iter().all(|uuid| !after.contains(uuid)));

        // The files stay where they are.
        let (before, after) = (
            serde_json::to_value(&original).unwrap(),
            serde_json::to_value(&copy).unwrap(),
        );
        assert_eq!(
            before["playables"][0]["path"],
            after["playables"][0]["path"]
        );
    }

    #[test]
    fn a_group_has_playable_sounds_through_the_groups_it_holds() {
        assert!(has_playable_sounds(&sound("s")));
        assert!(!has_playable_sounds(&group("empty", vec![])));
        assert!(!has_playable_sounds(&group(
            "hollow",
            vec![group("nested", vec![])]
        )));
        assert!(has_playable_sounds(&group(
            "full",
            vec![group("nested", vec![sound("s")])]
        )));
    }
}
