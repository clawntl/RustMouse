//! The commands and icons an app offers for the device's buttons, and
//! their C forms: `SiActionNodeEx` (`SiAppCmdWriteActions`) and `SiImage`
//! (`SiAppCmdWriteActionImages`), from the SDK's `siapp.h` types.

use std::ffi::{CString, c_char};
use std::ptr::null;

/// A node of the command tree: a set (0), a category (1) or a command (2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Action {
    /// `SiActionNodeType_t`.
    pub kind: u32,
    /// What the app gets back when the command is used.
    pub id: String,
    /// Its name for the user.
    pub label: String,
    /// More about it.
    pub description: Option<String>,
    /// What is in it.
    pub children: Vec<Action>,
}

/// The icon of a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// The command's id.
    pub id: String,
    /// The picture.
    pub source: ImageSource,
}

/// Where a picture is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    /// A picture in a file.
    File {
        /// Its path.
        path: String,
        /// Which one, if the file has several.
        index: u32,
    },
    /// A resource of an executable.
    Resource {
        /// The executable's path.
        file: String,
        /// The resource's name.
        id: String,
        /// The resource's type.
        kind: String,
    },
    /// The contents of a picture file.
    Data {
        /// The bytes.
        bytes: Vec<u8>,
        /// Which one, if there are several.
        index: u32,
    },
}

/// `SiActionNodeEx`.
#[repr(C)]
pub(crate) struct ActionNodeEx {
    size: u32,
    kind: u32,
    next: *const ActionNodeEx,
    children: *const ActionNodeEx,
    id: *const c_char,
    label: *const c_char,
    description: *const c_char,
}

/// `SiImage`: 0x30 bytes on x64, 0x2C on x86.
#[repr(C)]
pub(crate) struct SiImage {
    size: u32,
    kind: i32,
    id: *const c_char,
    union: [usize; 32 / size_of::<usize>()],
}

fn text(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

/// Strings in place: a `CString`'s bytes stay where they are when the
/// vector grows.
#[derive(Default)]
struct Strings(Vec<CString>);

impl Strings {
    fn keep(&mut self, s: &str) -> *const c_char {
        let s = text(s);
        let p = s.as_ptr();
        self.0.push(s);
        p
    }
}

/// A tree in its C form, valid as long as this lives.
#[derive(Default)]
pub(crate) struct Tree {
    nodes: Vec<ActionNodeEx>,
    strings: Strings,
}

impl Tree {
    pub(crate) fn new(list: &[Action]) -> Self {
        let mut tree = Self::default();
        let mut links = Vec::new();
        tree.add(list, &mut links);
        // The nodes no longer move from here on.
        let at: Vec<*const ActionNodeEx> = tree.nodes.iter().map(std::ptr::from_ref).collect();
        let pointer = |i: Option<usize>| i.map_or(null(), |i| at[i]);
        for (node, (next, children)) in tree.nodes.iter_mut().zip(links) {
            node.next = pointer(next);
            node.children = pointer(children);
        }
        tree
    }

    /// Adds siblings and what is below them; returns the first one's
    /// index. `links` gets each node's next sibling and first child.
    fn add(
        &mut self,
        list: &[Action],
        links: &mut Vec<(Option<usize>, Option<usize>)>,
    ) -> Option<usize> {
        let mut first = None;
        let mut last: Option<usize> = None;
        for a in list {
            let i = self.nodes.len();
            let node = ActionNodeEx {
                size: size_of::<ActionNodeEx>() as u32,
                kind: a.kind,
                next: null(),
                children: null(),
                id: self.strings.keep(&a.id),
                label: self.strings.keep(&a.label),
                description: match &a.description {
                    Some(d) => self.strings.keep(d),
                    None => null(),
                },
            };
            self.nodes.push(node);
            links.push((None, None));
            match last {
                Some(l) => links[l].0 = Some(i),
                None => first = Some(i),
            }
            last = Some(i);
            links[i].1 = self.add(&a.children, links);
        }
        first
    }

    /// The first node; null for an empty tree.
    pub(crate) fn root(&self) -> *const ActionNodeEx {
        self.nodes.first().map_or(null(), std::ptr::from_ref)
    }
}

/// Images in their C form, valid as long as this and the list they were
/// made from live.
pub(crate) struct Images<'a> {
    entries: Vec<SiImage>,
    _strings: Strings,
    _list: &'a [Image],
}

impl<'a> Images<'a> {
    pub(crate) fn new(list: &'a [Image]) -> Self {
        let mut strings = Strings::default();
        let entries = list
            .iter()
            .map(|image| {
                let mut union = [0; 32 / size_of::<usize>()];
                let mut keep = |s: &str| strings.keep(s) as usize;
                let kind = match &image.source {
                    ImageSource::File { path, index } => {
                        union[0] = keep(path);
                        union[1] = *index as usize;
                        1
                    }
                    ImageSource::Resource { file, id, kind } => {
                        union[0] = keep(file);
                        union[1] = keep(id);
                        union[2] = keep(kind);
                        2
                    }
                    ImageSource::Data { bytes, index } => {
                        union[0] = bytes.as_ptr() as usize;
                        union[1] = bytes.len();
                        union[2] = *index as usize;
                        3
                    }
                };
                SiImage {
                    size: size_of::<SiImage>() as u32,
                    kind,
                    id: strings.keep(&image.id),
                    union,
                }
            })
            .collect();
        Self {
            entries,
            _strings: strings,
            _list: list,
        }
    }

    pub(crate) fn entries(&self) -> &[SiImage] {
        &self.entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(kind: u32, id: &str, children: Vec<Action>) -> Action {
        Action {
            kind,
            id: id.into(),
            label: id.to_uppercase(),
            description: None,
            children,
        }
    }

    #[test]
    fn links() {
        let commands = vec![action(2, "a", vec![]), action(2, "b", vec![])];
        let list = [
            action(0, "one", vec![action(1, "c", commands)]),
            action(0, "two", vec![]),
        ];
        let tree = Tree::new(&list);
        let index = |p: *const ActionNodeEx| tree.nodes.iter().position(|n| std::ptr::eq(n, p));
        let links: Vec<_> = tree
            .nodes
            .iter()
            .map(|n| (n.kind, index(n.next), index(n.children)))
            .collect();
        assert_eq!(
            links,
            [
                (0, Some(4), Some(1)),
                (1, None, Some(2)),
                (2, Some(3), None),
                (2, None, None),
                (0, None, None),
            ]
        );
        assert_eq!(index(tree.root()), Some(0));
        assert!(Tree::new(&[]).root().is_null());
    }

    #[test]
    fn layouts() {
        let p = size_of::<usize>();
        assert_eq!(size_of::<ActionNodeEx>(), 8 + 5 * p);
        assert_eq!(size_of::<SiImage>(), 8 + p + 32);
    }
}
