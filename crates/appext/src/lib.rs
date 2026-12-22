//! What an app publishes to the server through files: its commands, their
//! images and its settings (`docs/spec/spaceware-ipc.md` §8).
//!
//! The files are `<process id>.<sync id>.{commands,images,settings}.xml` in
//! `%LOCALAPPDATA%\3Dconnexion\3DxWare\Cfg\Ext`. The client DLL writes them,
//! the server reads them, and either side may change the settings.
//!
//! Provenance: siappdll x64 4.3.26171.3006 (SHA-256 `f15edf12…d362`),
//! commands `0x180037ea0`, `0x18003dba0`, `0x18003ec30`; images
//! `0x180029c00`, `0x18002a9b0`; settings `0x180046290`, `0x180047900`; and
//! the files it writes (`bins/siappdll/examples/appprobe.rs`).

mod xml;

pub use xml::Element;

/// The directory of the files, below `%LOCALAPPDATA%`.
pub const DIRECTORY: &str = r"3Dconnexion\3DxWare\Cfg\Ext";

/// The setting that names the active action set.
pub const ACTION_SET: &str = "ActionSet";

/// Who publishes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppInfo {
    /// File name of the app, like `kicad.exe`.
    pub executable: String,
    pub sync_id: u32,
    /// How the app talks to the server: `S80` for siappdll, `MWM` for the
    /// Magellan window messages.
    pub transport: String,
    pub process_id: u32,
}

impl AppInfo {
    /// Name of one of the app's files.
    pub fn file_name(&self, kind: Kind) -> String {
        let suffix = match kind {
            Kind::Commands => "commands",
            Kind::Images => "images",
            Kind::Settings => "settings",
        };
        format!("{}.{}.{suffix}.xml", self.process_id, self.sync_id)
    }

    /// A whole file around `body`.
    fn document(&self, kind: Kind, body: Element) -> Element {
        let root = match kind {
            Kind::Commands => "AppCommandsExt",
            Kind::Images => "AppImagesExt",
            Kind::Settings => "AppSettingsExt",
        };
        Element::new(root)
            .with("Default", "false")
            .with("ExtFormatVersion", "1.0")
            .with("ThisFileVersion", "1.0")
            .child(
                Element::new("AppInfo")
                    .child(Element::text("ExecutableName", &self.executable))
                    .child(Element::text("SyncID", &self.sync_id.to_string()))
                    .child(Element::text("Transport", &self.transport))
                    .child(Element::text("ProcessID", &self.process_id.to_string())),
            )
            .child(body)
    }
}

/// The three files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Commands,
    Images,
    Settings,
}

/// A set, a category or a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Set,
    Category,
    Action,
}

/// One node of a command tree as an app passes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub kind: NodeKind,
    pub id: Option<String>,
    pub label: Option<String>,
    pub description: Option<String>,
    pub children: Vec<Node>,
}

impl Node {
    /// `None` for what the stock DLL leaves out: actions without an id,
    /// empty categories, sets inside sets.
    fn element(&self) -> Option<Element> {
        let (name, id_name, no_id, no_label) = match self.kind {
            NodeKind::Set => ("ActionSet", "ID", "Missing id", ""),
            NodeKind::Category => ("Category", "ID", "Missing Id", ""),
            NodeKind::Action => ("ButtonAction", "AppCmdID", "", "Missing Label"),
        };
        match self.kind {
            NodeKind::Category if self.children.is_empty() => return None,
            NodeKind::Action if self.id.is_none() => return None,
            _ => {}
        }
        let mut e = Element::new(name)
            .child(Element::text(id_name, self.id.as_deref().unwrap_or(no_id)))
            .child(Element::text(
                "Name",
                self.label.as_deref().unwrap_or(no_label),
            ));
        if let Some(d) = &self.description {
            e.children.push(Element::text("Description", d));
        }
        if self.kind != NodeKind::Action {
            let inner = self.children.iter().filter(|c| c.kind != NodeKind::Set);
            e.children.extend(inner.filter_map(Node::element));
        }
        Some(e)
    }
}

/// The commands file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commands(Element);

impl Default for Commands {
    fn default() -> Self {
        Self(Element::new("AppCommands"))
    }
}

/// What makes two children of a set the same thing.
fn key(e: &Element) -> (&str, Option<&str>) {
    // The stock DLL looks for `ID` only, which actions do not have: each new
    // action directly in a set then replaces the first old one. Not copied.
    (&e.name, e.value("ID").or_else(|| e.value("AppCmdID")))
}

impl Commands {
    /// Adds sets. A set already there gets the new name and description, and
    /// each new category or action replaces the old one of that id.
    pub fn merge(&mut self, sets: &[Node]) {
        for set in sets {
            // The stock DLL takes every node at the top for a set.
            let set = Node {
                kind: NodeKind::Set,
                ..set.clone()
            };
            let Some(new) = set.element() else { continue };
            let sets = &mut self.0.children;
            let Some(old) = sets.iter_mut().find(|s| key(s) == key(&new)) else {
                sets.push(new);
                continue;
            };
            let known = old.children.len();
            for c in new.children {
                let same = |o: &&mut Element| match c.name.as_str() {
                    "ID" | "Name" | "Description" => o.name == c.name,
                    _ => key(o) == key(&c),
                };
                match old.children[..known].iter_mut().find(same) {
                    Some(o) => *o = c,
                    None => old.children.push(c),
                }
            }
        }
    }

    /// The file.
    pub fn document(&self, info: &AppInfo) -> Element {
        info.document(Kind::Commands, self.0.clone())
    }
}

/// A name or number that identifies a Windows resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceName {
    Name(String),
    Number(u16),
}

impl std::fmt::Display for ResourceName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name(s) => f.write_str(s),
            Self::Number(n) => write!(f, "#{n}"),
        }
    }
}

/// Where an image comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    None,
    File {
        file: String,
        index: u32,
    },
    Resource {
        file: String,
        id: ResourceName,
        kind: ResourceName,
        index: u32,
    },
    /// The bytes of an image file.
    Data {
        data: Vec<u8>,
        index: u32,
    },
    /// Characters of a symbol font.
    Glyph {
        font: String,
        glyphs: String,
    },
}

/// The image of a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// The command's id.
    pub id: String,
    pub source: ImageSource,
}

impl Image {
    fn element(&self) -> Element {
        let index = |i: &u32| Element::text("Index", &i.to_string());
        let image = Element::new("Image");
        let image = match &self.source {
            ImageSource::None => image,
            ImageSource::File { file, index: i } => image
                .with("Type", "File")
                .child(Element::text("File", file))
                .child(index(i)),
            // The stock DLL writes a numeric id into `Type` and then
            // overwrites it. Not copied.
            ImageSource::Resource {
                file,
                id,
                kind,
                index: i,
            } => image.with("Type", "Resource").child(
                Element::new("Resource")
                    .child(Element::text("File", file))
                    .child(Element::text("ID", &id.to_string()))
                    .child(Element::text("Type", &kind.to_string()))
                    .child(index(i)),
            ),
            ImageSource::Data { data, index: i } => image
                .with("Type", "Data")
                .child(index(i))
                .child(Element::text("Data", &base64(data)).with("encoding", "base64")),
            ImageSource::Glyph { font, glyphs } => image
                .with("Type", "Glyph")
                .child(Element::text("FontFamily", font))
                .child(Element::text("Glyphs", glyphs)),
        };
        Element::new("AppImage")
            .child(Element::text("AppCmdID", &self.id))
            .child(image)
    }
}

fn base64(data: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = c
            .iter()
            .chain([&0, &0])
            .take(3)
            .fold(0u32, |n, b| n << 8 | u32::from(*b));
        for i in 0..4 {
            out.push(if i <= c.len() {
                char::from(DIGITS[(n >> (18 - 6 * i)) as usize & 63])
            } else {
                '='
            });
        }
    }
    out
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace()) {
        let digit = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        bits = bits << 6 | u32::from(digit);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

/// The image file of command `id` in the text of an images file, if the app
/// gave its bytes.
pub fn image_data(document: &str, id: &str) -> Option<Vec<u8>> {
    let id = format!("<AppCmdID>{id}</AppCmdID>");
    let image = &document[document.find(&id)? + id.len()..];
    let image = &image[..image.find("</AppImage>")?];
    let data = &image[image.find("<Data")?..];
    let data = &data[data.find('>')? + 1..];
    unbase64(&data[..data.find('<')?])
}

/// The images file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Images(Vec<Image>);

impl Images {
    /// Adds images; each replaces an earlier one of the same id and goes to
    /// the end.
    pub fn merge(&mut self, images: Vec<Image>) {
        for image in images {
            self.0.retain(|i| i.id != image.id);
            self.0.push(image);
        }
    }

    /// The file.
    pub fn document(&self, info: &AppInfo) -> Element {
        let mut body = Element::new("AppImages");
        body.children = self.0.iter().map(Image::element).collect();
        info.document(Kind::Images, body)
    }
}

/// The settings file: names and values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings(Vec<(String, String)>);

impl Settings {
    /// The value of a setting.
    pub fn get(&self, id: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, v)| v.as_str())
    }

    /// Adds or changes a setting.
    pub fn set(&mut self, id: &str, value: &str) {
        match self.0.iter_mut().find(|(k, _)| k == id) {
            Some((_, v)) => *v = value.into(),
            None => self.0.push((id.into(), value.into())),
        }
    }

    /// The file.
    pub fn document(&self, info: &AppInfo) -> Element {
        let mut body = Element::new("AppSettings");
        body.children = self
            .0
            .iter()
            .map(|(k, v)| {
                Element::new("Setting")
                    .with("ID", k)
                    .child(Element::text("Value", v))
            })
            .collect();
        info.document(Kind::Settings, body)
    }

    /// Reads a settings file; `None` if it is not one.
    pub fn parse(file: &str) -> Option<Self> {
        let root = Element::parse(file)?;
        if root.name != "AppSettingsExt" {
            return None;
        }
        let mut settings = Self::default();
        for s in &root.get("AppSettings")?.children {
            let id = s.attributes.iter().find(|(k, _)| k == "ID");
            if let (Some((_, id)), Some(value)) = (id, s.value("Value")) {
                settings.set(id, value);
            }
        }
        Some(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> AppInfo {
        AppInfo {
            executable: "app.exe".into(),
            sync_id: 7,
            transport: "S80".into(),
            process_id: 42,
        }
    }

    fn node(kind: NodeKind, id: &str, label: &str, children: Vec<Node>) -> Node {
        Node {
            kind,
            id: Some(id.into()),
            label: Some(label.into()),
            description: None,
            children,
        }
    }

    fn body(e: &Element) -> String {
        let file = e.to_file();
        let at = file.find("</AppInfo>").unwrap() + 10;
        file[at..].to_owned()
    }

    #[test]
    fn base64_padding() {
        for (data, text) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v")] {
            assert_eq!(base64(data.as_bytes()), text);
        }
        assert_eq!(base64(&[0xFB, 0xFF, 0xFE]), "+//+");
        for data in [&b""[..], b"a", b"ab", b"abc", &[0xFB, 0xFF, 0xFE, 0]] {
            assert_eq!(unbase64(&base64(data)).unwrap(), data);
        }
        assert_eq!(unbase64("a-b"), None);
    }

    #[test]
    fn image_of_a_command() {
        let image = |id: &str, source| Image {
            id: id.into(),
            source,
        };
        let data = |d: &[u8]| ImageSource::Data {
            data: d.into(),
            index: 0,
        };
        let mut images = Images::default();
        images.merge(vec![
            image("none", ImageSource::None),
            image("line", data(b"<svg/>")),
            image("line2", data(b"other")),
        ]);
        let file = images.document(&info()).to_file();
        assert_eq!(image_data(&file, "line").unwrap(), b"<svg/>");
        assert_eq!(image_data(&file, "line2").unwrap(), b"other");
        assert_eq!(image_data(&file, "none"), None);
        assert_eq!(image_data(&file, "lin"), None);
    }

    #[test]
    fn commands_merge() {
        use NodeKind::{Action, Category, Set};
        let mut c = Commands::default();
        let a = |id: &str, label: &str| node(Action, id, label, vec![]);
        c.merge(&[node(
            Set,
            "S",
            "One",
            vec![
                node(
                    Category,
                    "F",
                    "File",
                    vec![a("open", "Open"), a("new", "New")],
                ),
                node(Category, "EMPTY", "Empty", vec![]),
                a("top", "Top"),
                a("last", "Last"),
            ],
        )]);
        c.merge(&[node(
            Set,
            "S",
            "Two",
            vec![
                node(Category, "F", "File", vec![a("save", "Save")]),
                a("last", "LAST"),
                a("more", "More"),
            ],
        )]);
        let b = |id: &str, name: &str| {
            format!("<ButtonAction><AppCmdID>{id}</AppCmdID><Name>{name}</Name></ButtonAction>")
        };
        assert_eq!(
            body(&c.document(&info())),
            format!(
                "<AppCommands><ActionSet><ID>S</ID><Name>Two</Name><Category><ID>F</ID>\
                 <Name>File</Name>{}</Category>{}{}{}</ActionSet></AppCommands></AppCommandsExt>",
                b("save", "Save"),
                b("top", "Top"),
                b("last", "LAST"),
                b("more", "More")
            )
        );
    }

    #[test]
    fn numeric_resource_ids_are_kept() {
        let mut i = Images::default();
        i.merge(vec![Image {
            id: "A".into(),
            source: ImageSource::Resource {
                file: "a.dll".into(),
                id: ResourceName::Number(101),
                kind: ResourceName::Number(10),
                index: 0,
            },
        }]);
        assert!(
            body(&i.document(&info())).contains("<ID>#101</ID><Type>#10</Type><Index>0</Index>")
        );
    }

    #[test]
    fn settings_round_trip() {
        let mut s = Settings::default();
        s.set("a.b", "1");
        s.set("<k>", "x & y");
        s.set("a.b", "2");
        s.set("empty", "");
        let back = Settings::parse(&s.document(&info()).to_file()).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.get("a.b"), Some("2"));
        assert_eq!(back.get("A.B"), None);
        assert_eq!(Settings::parse("<AppCommandsExt/>"), None);
        assert_eq!(info().file_name(Kind::Settings), "42.7.settings.xml");
    }
}
