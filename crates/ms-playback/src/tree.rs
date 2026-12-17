//! What the engine needs to know about the playables: an index of the soundboards by uuid.
//!
//! The models of `ms-core` are plain data: a group has no parent pointer and the tree is not
//! walked by the engine itself. [`Library`] flattens the soundboards once per
//! [`PlaybackEngine::sync`](crate::PlaybackEngine::sync), so that the engine finds a playable
//! by its uuid, knows where it sits (its ancestors, for the `playing` and `notPlaying`
//! events) and how loud it plays.

use std::collections::HashMap;
use std::path::PathBuf;

use ms_core::models::{BaseData, GroupBusyPolicy, GroupMode, PlayableNode, SoundboardData};

/// Every soundboard and every playable in it, by uuid.
#[derive(Debug, Default, Clone)]
pub(crate) struct Library {
    /// The uuids of the soundboards, in the order the application lists them.
    boards: Vec<String>,
    nodes: HashMap<String, Node>,
}

/// A soundboard, a group or a sound.
#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub(crate) uuid: String,
    /// `None` for a soundboard.
    pub(crate) parent: Option<String>,
    /// The direct children in display order. Empty for a sound.
    pub(crate) children: Vec<String>,
    pub(crate) kind: NodeKind,
    /// The node's own share of the volume, as saved.
    volume: f64,
}

#[derive(Debug, Clone)]
pub(crate) enum NodeKind {
    Soundboard,
    Group {
        mode: GroupMode,
        busy_policy: GroupBusyPolicy,
    },
    Sound {
        path: PathBuf,
    },
}

impl Node {
    pub(crate) fn is_group(&self) -> bool {
        matches!(self.kind, NodeKind::Group { .. })
    }

    /// A sound or a group: something a launch can start from.
    pub(crate) fn is_playable(&self) -> bool {
        !matches!(self.kind, NodeKind::Soundboard)
    }
}

impl Library {
    pub(crate) fn build(boards: &[SoundboardData]) -> Self {
        let mut library = Self::default();
        for board in boards {
            library.boards.push(board.base.uuid.clone());
            library.link(None, &board.base, NodeKind::Soundboard);
            library.register(&board.base.uuid, &board.children);
        }
        library
    }

    /// Adds the children below their container, recursively.
    fn register(&mut self, parent: &str, children: &[PlayableNode]) {
        for child in children {
            let kind = match child {
                PlayableNode::Sound(sound) => NodeKind::Sound {
                    path: sound.path.clone(),
                },
                PlayableNode::Group(group) => NodeKind::Group {
                    mode: group.mode,
                    busy_policy: group.busy_policy,
                },
            };
            self.link(Some(parent), child.base(), kind);
            if let PlayableNode::Group(group) = child {
                self.register(&group.base.uuid, &group.children);
            }
        }
    }

    /// Puts a node in the index, as the last child of its parent.
    fn link(&mut self, parent: Option<&str>, base: &BaseData, kind: NodeKind) {
        self.nodes.insert(
            base.uuid.clone(),
            Node {
                uuid: base.uuid.clone(),
                parent: parent.map(str::to_owned),
                children: Vec::new(),
                kind,
                volume: base.volume,
            },
        );
        if let Some(parent) = parent.and_then(|parent| self.nodes.get_mut(parent)) {
            parent.children.push(base.uuid.clone());
        }
    }

    pub(crate) fn get(&self, uuid: &str) -> Option<&Node> {
        self.nodes.get(uuid)
    }

    /// Every group of every soundboard, each one before the groups nested in it.
    pub(crate) fn groups(&self) -> Vec<String> {
        let mut groups = Vec::new();
        for board in &self.boards {
            self.collect_groups(board, &mut groups);
        }
        groups
    }

    /// The groups nested in a container, each one before the groups nested in it; the
    /// container itself is not part of it.
    pub(crate) fn nested_groups(&self, container: &str) -> Vec<String> {
        let mut groups = Vec::new();
        self.collect_groups(container, &mut groups);
        groups
    }

    fn collect_groups(&self, container: &str, groups: &mut Vec<String>) {
        let Some(node) = self.nodes.get(container) else {
            return;
        };
        for child in &node.children {
            if self.is_group(child) {
                groups.push(child.clone());
                self.collect_groups(child, groups);
            }
        }
    }

    pub(crate) fn is_group(&self, uuid: &str) -> bool {
        self.nodes.get(uuid).is_some_and(Node::is_group)
    }

    /// The uuids from the soundboard down to the playable, the playable included
    /// (`getHierarchy()`). Empty for a uuid the library does not know.
    pub(crate) fn hierarchy(&self, uuid: &str) -> Vec<String> {
        if !self.nodes.contains_key(uuid) {
            return Vec::new();
        }
        let mut path = Vec::new();
        let mut cursor = Some(uuid.to_owned());
        while let Some(uuid) = cursor {
            path.push(uuid.clone());
            cursor = self.nodes.get(&uuid).and_then(|node| node.parent.clone());
        }
        path.reverse();
        path
    }

    /// The volume a sound plays at (`getVolume()`): its own share multiplied by that of every
    /// group it lies in and by the soundboard's.
    pub(crate) fn effective_volume(&self, uuid: &str) -> f64 {
        self.hierarchy(uuid)
            .into_iter()
            .filter_map(|uuid| self.nodes.get(&uuid).map(|node| node.volume))
            .product()
    }

    /// Whether the group still has at least one playable sound, looking through nested groups
    /// (`hasPlayableSounds()`).
    pub(crate) fn has_playable_sounds(&self, group: &str) -> bool {
        self.children(group)
            .iter()
            .any(|child| match self.nodes.get(child) {
                Some(node) if node.is_group() => self.has_playable_sounds(child),
                Some(_) => true,
                None => false,
            })
    }

    /// The uuids of the direct children of a container.
    pub(crate) fn children(&self, uuid: &str) -> &[String] {
        self.nodes
            .get(uuid)
            .map(|node| node.children.as_slice())
            .unwrap_or_default()
    }

    /// Every sound under a playable, nested groups included, in display order
    /// (`getAllSounds()`); a sound gives itself. `None` for a uuid the library does not know.
    /// A soundboard gives every sound in it.
    pub(crate) fn sounds_under(&self, uuid: &str) -> Option<Vec<String>> {
        self.nodes.get(uuid)?;
        let mut sounds = Vec::new();
        self.collect_sounds(uuid, &mut sounds);
        Some(sounds)
    }

    fn collect_sounds(&self, uuid: &str, sounds: &mut Vec<String>) {
        match self.nodes.get(uuid).map(|node| &node.kind) {
            Some(NodeKind::Group { .. }) | Some(NodeKind::Soundboard) => {
                for child in &self.nodes[uuid].children {
                    self.collect_sounds(child, sounds);
                }
            }
            Some(NodeKind::Sound { .. }) => sounds.push(uuid.to_owned()),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use ms_core::models::{BaseData, GroupBusyPolicy, GroupData, SoundData};

    use super::*;

    /// A board with a sound, and a sequence group holding a sound and a nested group with a
    /// sound of its own.
    fn library() -> Library {
        let sound = |uuid: &str, volume: f64| {
            PlayableNode::Sound(SoundData {
                base: BaseData {
                    uuid: uuid.to_owned(),
                    name: uuid.to_owned(),
                    volume,
                    keys: Vec::new(),
                },
                path: PathBuf::from(format!("C:/audio/{uuid}.mp3")),
            })
        };
        let group = |uuid: &str, mode: GroupMode, volume: f64, children: Vec<PlayableNode>| {
            PlayableNode::Group(GroupData {
                base: BaseData {
                    uuid: uuid.to_owned(),
                    name: uuid.to_owned(),
                    volume,
                    keys: Vec::new(),
                },
                children,
                mode,
                busy_policy: GroupBusyPolicy::App,
                progress: None,
            })
        };
        Library::build(&[SoundboardData {
            base: BaseData {
                uuid: "board".to_owned(),
                name: "Board".to_owned(),
                volume: 0.5,
                keys: Vec::new(),
            },
            linked_folder: None,
            children: vec![
                sound("s0", 1.0),
                group(
                    "outer",
                    GroupMode::Sequence,
                    0.8,
                    vec![
                        sound("s1", 0.5),
                        group("inner", GroupMode::Shuffle, 0.25, vec![sound("s2", 1.0)]),
                    ],
                ),
            ],
        }])
    }

    #[test]
    fn nodes_know_their_place() {
        let library = library();
        assert!(library.get("board").is_some_and(|node| !node.is_playable()));
        assert!(library.get("outer").is_some_and(Node::is_group));
        assert!(!library.get("s1").is_some_and(Node::is_group));
        assert!(library.get("s1").is_some_and(Node::is_playable));
        assert!(library.get("missing").is_none());
        assert_eq!(library.children("outer"), ["s1", "inner"]);
        assert_eq!(library.children("s1"), Vec::<String>::new());
    }

    #[test]
    fn hierarchies_run_from_the_soundboard_down() {
        let library = library();
        assert_eq!(library.hierarchy("s2"), ["board", "outer", "inner", "s2"]);
        assert_eq!(library.hierarchy("outer"), ["board", "outer"]);
        assert_eq!(library.hierarchy("board"), ["board"]);
        assert_eq!(library.hierarchy("missing"), Vec::<String>::new());
        assert_eq!(library.effective_volume("s0"), 0.5);
        assert!((library.effective_volume("s1") - 0.2).abs() < 1e-12);
        assert!((library.effective_volume("s2") - 0.1).abs() < 1e-12);
    }

    #[test]
    fn groups_and_sounds_are_listed_in_display_order() {
        let library = library();
        assert_eq!(library.groups(), ["outer", "inner"]);
        // A soundboard gives every sound in it, a soundboard without any none.
        assert_eq!(
            library.sounds_under("board"),
            Some(vec!["s0".to_owned(), "s1".to_owned(), "s2".to_owned()])
        );
        assert_eq!(library.sounds_under("inner"), Some(vec!["s2".to_owned()]));
        assert_eq!(library.sounds_under("s1"), Some(vec!["s1".to_owned()]));
        assert_eq!(library.sounds_under("missing"), None);
    }

    #[test]
    fn playable_sounds_are_looked_up_through_nested_groups() {
        let library = library();
        assert!(library.has_playable_sounds("board"));
        assert!(library.has_playable_sounds("outer"));
        assert!(library.has_playable_sounds("inner"));

        // A group holding only an empty group has nothing to play.
        let base = |uuid: &str| BaseData {
            uuid: uuid.to_owned(),
            name: uuid.to_owned(),
            volume: 1.0,
            keys: Vec::new(),
        };
        let group = |uuid: &str, children: Vec<PlayableNode>| {
            PlayableNode::Group(GroupData {
                base: base(uuid),
                children,
                mode: GroupMode::Shuffle,
                busy_policy: GroupBusyPolicy::App,
                progress: None,
            })
        };
        let empty = SoundboardData {
            base: base("board"),
            linked_folder: None,
            children: vec![group("outer", vec![group("inner", Vec::new())])],
        };
        let library = Library::build(&[empty]);
        assert!(!library.has_playable_sounds("outer"));
        assert!(!library.has_playable_sounds("inner"));
        assert_eq!(library.sounds_under("outer"), Some(Vec::new()));
        assert_eq!(library.sounds_under("board"), Some(Vec::new()));
        assert_eq!(library.groups(), ["outer", "inner"]);
    }
}
