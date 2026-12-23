//! The commands and icons an app offers for the device's buttons.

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
