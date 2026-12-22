//! Icons drawn for RustMouse: for what an application has none of, and to
//! choose from.

/// A drawing on 24 by 24 units: its name, its title for people, a filled
/// shape and lines, both as SVG paths.
type Drawing = (&'static str, &'static str, &'static str, &'static str);

const NONE: &str = "";

#[rustfmt::skip]
const DRAWINGS: &[Drawing] = &[
    // Commands of every application.
    ("esc", "Esc", NONE, "M12 3a9 9 0 1 0 0 18 9 9 0 1 0 0-18ZM8.5 8.5l7 7M15.5 8.5l-7 7"),
    ("enter", "Enter", NONE, "M20 5V13H5M9 9 5 13l4 4"),
    ("copy", "Copy", "M9 9H20V20H9Z", "M5 15H4V4H15V5"),
    ("paste", "Paste", "M8 3H16V7H8Z", "M8 5H5V21H19V5H16M9 12H15M9 16H15"),
    ("cut", "Cut", NONE, "M6 15a3 3 0 1 0 0 6 3 3 0 1 0 0-6ZM18 15a3 3 0 1 0 0 6 3 3 0 1 0 0-6ZM16.3 15.5 7 3M7.7 15.5 17 3"),
    ("undo", "Undo", NONE, "M8 4 3 9l5 5M3 9H15a5.5 5.5 0 0 1 0 11H9"),
    ("redo", "Redo", NONE, "M16 4l5 5-5 5M21 9H9a5.5 5.5 0 0 0 0 11h6"),
    ("save", "Save", "M7 13H17V20H7Z", "M4 4H16L20 8V20H4ZM8 4V9H15V4"),
    ("new", "New", NONE, "M6 3H14L19 8V21H6ZM14 3V8H19M12.5 11.5v6M9.5 14.5h6"),
    ("open", "Open", "M3 20 6 10H22L19 20Z", "M3 20V5H9L11 7.5H19V10"),
    ("folder", "Folder", "M3 9H21V20H3Z", "M3 9V5H9L11 7.5H21V9"),
    ("print", "Print", "M4 9H20V17H4Z", "M7 9V3H17V9M7 14H17V21H7Z"),
    ("select-all", "Select All", "M8 8H16V16H8Z", "M4 7V4H7M10.5 4h3M17 4h3V7M20 10.5v3M20 17v3H17M13.5 20h-3M7 20H4V17M4 13.5v-3"),
    ("delete", "Delete", NONE, "M4 6.5H20M9 6.5V3.5H15V6.5M6 6.5 7 21H17L18 6.5M10 10.5v6.5M14 10.5v6.5"),
    ("find", "Find", NONE, "M10.5 4a6.5 6.5 0 1 0 0 13 6.5 6.5 0 1 0 0-13ZM15.5 15.5 21 21"),
    ("zoom-in", "Zoom In", NONE, "M10.5 4a6.5 6.5 0 1 0 0 13 6.5 6.5 0 1 0 0-13ZM15.5 15.5 21 21M10.5 7.5v6M7.5 10.5h6"),
    ("zoom-out", "Zoom Out", NONE, "M10.5 4a6.5 6.5 0 1 0 0 13 6.5 6.5 0 1 0 0-13ZM15.5 15.5 21 21M7.5 10.5h6"),
    ("close", "Close", NONE, "M4 4H20V20H4ZM9 9l6 6M15 9l-6 6"),
    ("plus", "Add", NONE, "M12 4V20M4 12H20"),
    ("check", "Finish", NONE, "M4 13l5.5 5.5L20 6"),
    ("list", "List", NONE, "M9 6H20M9 12H20M9 18H20M4.5 6h.1M4.5 12h.1M4.5 18h.1"),
    ("settings", "Settings", NONE, "M4 7H13M17 7H20M4 17H7M11 17H20M15 5a2 2 0 1 0 0 4 2 2 0 1 0 0-4ZM9 15a2 2 0 1 0 0 4 2 2 0 1 0 0-4Z"),
    ("gear", "Gear", NONE, "M12 9a3 3 0 1 0 0 6 3 3 0 1 0 0-6ZM10.5 3h3l.5 2.6 2 .9 2.2-1.5 2.1 2.1L18.8 9.3l.8 2H22v2.4l-2.4.5-.8 2 1.5 2.2-2.1 2.1-2.2-1.5-2 .9-.5 2.6h-3L10 19.9l-2-.9-2.2 1.5-2.1-2.1 1.5-2.2-.8-2L2 13.7v-2.4l2.4-.5.8-2L3.7 6.6l2.1-2.1L8 6l2-.8Z"),
    ("refresh", "Refresh", NONE, "M19.5 9A8 8 0 0 0 5 8M5 3.5V8H9.5M4.5 15A8 8 0 0 0 19 16M19 20.5V16H14.5"),
    ("swap", "Swap", NONE, "M4 8H19M15 4l4 4-4 4M20 16H5M9 12l-4 4 4 4"),
    ("eye", "Show", NONE, "M2.5 12C6 6.5 18 6.5 21.5 12 18 17.5 6 17.5 2.5 12ZM12 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 1 0 0-5Z"),
    ("lock", "Lock", "M5 11H19V21H5Z", "M8 11V8a4 4 0 0 1 8 0V11"),
    ("tag", "Label", NONE, "M4 4H12L21 13 13 21 4 12ZM8 8h.1"),
    ("flag", "Flag", "M6 4H19L16 8.5 19 13H6Z", "M6 4V21"),
    ("star", "Star", NONE, "M12 3l2.7 5.7 6.3.8-4.6 4.3 1.2 6.2L12 17l-5.6 3 1.2-6.2L3 9.5l6.3-.8Z"),
    ("heart", "Heart", NONE, "M12 20C2 13 3 5 8 5c2.5 0 4 2.5 4 2.5S13.5 5 16 5c5 0 6 8-4 15Z"),
    ("flash", "Flash", "M13 2 5 14H11L10 22 19 9H13Z", NONE),
    ("light", "Light", NONE, "M9 17C9 14 6 13 6 9a6 6 0 0 1 12 0c0 4-3 5-3 8ZM9.5 20.5h5"),
    ("palette", "Color", NONE, "M12 3C6 3 3 7.5 3 12s4 9 9 9c2 0 2-1.5 1.5-3s.5-3 2.5-3h2c2 0 3-1.5 3-4 0-4.5-4-8-9-8ZM8 8h.1M13 7h.1M7 13h.1M17 10h.1"),
    ("picture", "Picture", NONE, "M3 5H21V19H3ZM3 16l5-5 4 4 3-3 6 5M15.5 8.5h.1"),
    ("text", "Text", NONE, "M5 7V4H19V7M12 4V20M9 20H15"),
    ("code", "Code", NONE, "M8 7l-5 5 5 5M16 7l5 5-5 5M14 4l-4 16"),
    ("function", "Function", NONE, "M4 5H10M7 5V19M4 19H10M13 9l7 8M20 9l-7 8"),
    ("measure", "Measure", NONE, "M3 16 16 3l5 5L8 21ZM7 12l2 2M10 9l3 3M13 6l2 2"),
    ("keyboard", "Keyboard", NONE, "M2.5 6H21.5V18H2.5ZM6 9.5h.1M10 9.5h.1M14 9.5h.1M18 9.5h.1M7 14.5H17"),
    ("mouse", "Mouse", NONE, "M12 3a5.5 5.5 0 0 0-5.5 5.5v7a5.5 5.5 0 0 0 11 0v-7A5.5 5.5 0 0 0 12 3ZM12 7v3"),
    ("mouse-left", "Left Click", "M11.5 3A5.5 5.5 0 0 0 6.5 8.5V11H11.5Z", "M12 3a5.5 5.5 0 0 0-5.5 5.5v7a5.5 5.5 0 0 0 11 0v-7A5.5 5.5 0 0 0 12 3Z"),
    ("mouse-right", "Right Click", "M12.5 3A5.5 5.5 0 0 1 17.5 8.5V11H12.5Z", "M12 3a5.5 5.5 0 0 0-5.5 5.5v7a5.5 5.5 0 0 0 11 0v-7A5.5 5.5 0 0 0 12 3Z"),
    ("mouse-middle", "Middle Click", "M10.5 6H13.5V11H10.5Z", "M12 3a5.5 5.5 0 0 0-5.5 5.5v7a5.5 5.5 0 0 0 11 0v-7A5.5 5.5 0 0 0 12 3Z"),
    // Windows and media.
    ("window", "Window", NONE, "M3 4H21V20H3ZM3 8.5H21"),
    ("windows", "Windows", "M3 4H13V12H3Z", "M16 8H21V20H8V15"),
    ("desktop", "Desktop", NONE, "M3 4H21V16H3ZM9 20H15M12 16V20"),
    ("full-screen", "Full Screen", NONE, "M4 9V4H9M15 4H20V9M20 15V20H15M9 20H4V15"),
    ("minimize", "Minimize", NONE, "M5 18H19"),
    ("sidebar", "Sidebar", "M3 4H9V20H3Z", "M3 4H21V20H3Z"),
    ("screenshot", "Screenshot", NONE, "M3 7H7L9 4H15L17 7H21V19H3ZM12 9a3.5 3.5 0 1 0 0 7 3.5 3.5 0 1 0 0-7Z"),
    ("globe", "Web Page", NONE, "M12 3a9 9 0 1 0 0 18 9 9 0 1 0 0-18ZM3 12H21M12 3c-5 5-5 13 0 18M12 3c5 5 5 13 0 18"),
    ("home", "Home", NONE, "M3 12l9-8 9 8M6 10V20H18V10"),
    ("play", "Play", "M7 4 20 12 7 20Z", NONE),
    ("next", "Next", "M5 5 15 12 5 19Z", "M18.5 5V19"),
    ("previous", "Previous", "M19 5 9 12 19 19Z", "M5.5 5V19"),
    ("volume-up", "Volume Up", "M3 9H7L12 5V19L7 15H3Z", "M15.5 9a4 4 0 0 1 0 6M18 6a8 8 0 0 1 0 12"),
    ("volume-down", "Volume Down", "M3 9H7L12 5V19L7 15H3Z", "M15.5 9a4 4 0 0 1 0 6"),
    ("mute", "Mute", "M3 9H7L12 5V19L7 15H3Z", "M16 9.5l5 5M21 9.5l-5 5"),
    ("arrow-left", "Arrow Left", NONE, "M20 12H4M10 6l-6 6 6 6"),
    ("arrow-right", "Arrow Right", NONE, "M4 12H20M14 6l6 6-6 6"),
    ("arrow-up", "Arrow Up", NONE, "M12 20V4M6 10l6-6 6 6"),
    ("arrow-down", "Arrow Down", NONE, "M12 4V20M6 14l6 6 6-6"),
    ("rotate-left", "Rotate Left", NONE, "M5 9a8 8 0 1 1-1 5M5 3.5V9H10.5"),
    ("rotate-right", "Rotate Right", NONE, "M19 9a8 8 0 1 0 1 5M19 3.5V9H13.5"),
    // Motion of the device.
    ("lock-turn", "Lock Rotation", "M9 12H15V17H9Z", "M10 12v-1.5a2 2 0 0 1 4 0V12M20 7A9.5 9.5 0 0 0 4 7M4 3V7H8M4 18a9.5 9.5 0 0 0 16 0M20 21.5V18H16"),
    ("lock-move", "Lock Movement", "M9 11H15V16H9Z", "M10 11V9.5a2 2 0 0 1 4 0V11M12 5V2M10.5 3.5 12 2l1.5 1.5M12 19v3M10.5 20.5 12 22l1.5-1.5M5 12H2M3.5 10.5 2 12l1.5 1.5M19 12h3M20.5 10.5 22 12l-1.5 1.5"),
    ("one-way", "One Direction", NONE, "M3 12H21M16 7l5 5-5 5M12 4v3M12 17v3"),
    ("faster", "Faster", "M3 6 11 12 3 18ZM12 6 20 12 12 18Z", NONE),
    ("slower", "Slower", "M21 6 13 12 21 18ZM12 6 4 12 12 18Z", NONE),
    // Sketching.
    ("sketch", "Sketch", "M4 20 5 15 9 19Z", "M5 15 16 4l4 4L9 19M13.5 6.5l4 4"),
    ("line", "Line", NONE, "M6 18 18 6M5 17H7V19H5ZM17 5H19V7H17Z"),
    ("rectangle", "Rectangle", "M4 6H20V18H4Z", NONE),
    ("circle", "Circle", "M12 4a8 8 0 1 0 0 16 8 8 0 1 0 0-16Z", "M12 12h.1"),
    ("ellipse", "Ellipse", "M12 7a9 5 0 1 0 0 10 9 5 0 1 0 0-10Z", NONE),
    ("arc", "Arc", NONE, "M4 18A12 12 0 0 1 20 18M3 17H5V19H3ZM19 17H21V19H19Z"),
    ("polygon", "Polygon", "M7 4H17L22 12 17 20H7L2 12Z", NONE),
    ("spline", "Spline", NONE, "M4 18C8 2 16 22 20 6M3 17H5V19H3ZM19 5H21V7H19Z"),
    ("point", "Point", "M12 10a2 2 0 1 0 0 4 2 2 0 1 0 0-4Z", "M12 3V7M12 17V21M3 12H7M17 12H21"),
    ("slot", "Slot", "M8 8H16A4 4 0 0 1 16 16H8A4 4 0 0 1 8 8Z", NONE),
    ("construction", "Construction", NONE, "M5 19l2.5-2.5M10 14l4-4M16.5 7.5 19 5"),
    ("dimension", "Dimension", NONE, "M4 5V19M20 5V19M4 12H20M7.5 8.5 4 12l3.5 3.5M16.5 8.5 20 12l-3.5 3.5"),
    ("constraint", "Constraint", NONE, "M5 20V8M5 20H19M5 14H11V20"),
    ("trim", "Trim", NONE, "M12 3V10M4 12H9M15 12H20M12 14v2M12 19v2M10 10l4 4M14 10l-4 4"),
    ("extend", "Extend", NONE, "M4 12H15M11 8l4 4-4 4M20 4V20"),
    ("split", "Split", "M4 6H10V18H4ZM14 6H20V18H14Z", "M12 3V21"),
    ("offset", "Offset", NONE, "M4 20V4H20M9 20V9H20"),
    ("project", "Project", "M4 17 12 14 20 17 12 20Z", "M12 3V11M9 8l3 3 3-3"),
    ("fillet", "Fillet", NONE, "M4 4V10A10 10 0 0 0 14 20H20M4 14v6h6"),
    ("chamfer", "Chamfer", NONE, "M4 4V11L13 20H20M4 15v5h5"),
    ("magnet", "Snap", NONE, "M5 4V12a7 7 0 0 0 14 0V4H15V12a3 3 0 0 1-6 0V4ZM5 8H9M15 8H19"),
    // Solids and surfaces.
    ("extrude", "Extrude", "M4 16 12 13 20 16 12 19.5Z", "M4 16V19L12 22.5 20 19V16M12 10V2M8.5 5.5 12 2l3.5 3.5"),
    ("revolve", "Revolve", "M12 5 18 8V16L12 19Z", "M12 2V22M8 18C3 17 2 14 4 11M4.5 15 3 11l4-1"),
    ("sweep", "Sweep", "M3 15H9V21H3Z", "M6 15C6 7 12 11 14 6M18 3l-1 6M18 3l-5.5 2.5"),
    ("loft", "Loft", "M8 4H16L21 20H3Z", "M8 4H16M3 20H21"),
    ("thicken", "Thicken", "M3 10 12 6 21 10 12 14Z", "M3 10V14L12 18 21 14V10M12 14V18"),
    ("cube", "Box", "M12 3 20 7.5V16.5L12 21 4 16.5V7.5Z", "M4 7.5 12 12 20 7.5M12 12V21"),
    ("shell", "Shell", "M4 5H20V20H4Z", "M8 5V16H16V5"),
    ("draft", "Draft", "M8 5H16L20 20H4Z", "M12 5V20"),
    ("hole", "Hole", "M3 12 12 7 21 12 12 17Z", "M12 9.5a3.5 2 0 1 0 0 5 3.5 2 0 1 0 0-5M3 12V15L12 20 21 15V12"),
    ("screw", "Screw", "M7 3H17V7H7Z", "M9 7V18L12 21 15 18V7M9 11l6-2M9 14.5l6-2M9 18l6-2"),
    ("spring", "Spring", NONE, "M5 5C10 2 19 4 19 6S5 8 5 10s14 1 14 3-14 1-14 3 9 4 14 2"),
    ("combine", "Combine", "M4 4H15V15H4Z", "M15 9H20V20H9V15"),
    ("sheet", "Sheet Metal", "M3 8 10 4 21 8 14 12Z", "M14 12V20L21 16V8M3 8V9.5L14 13.5"),
    ("surface", "Surface", "M3 9C8 4 14 12 21 7V16C14 21 8 13 3 18Z", NONE),
    ("plane", "Plane", "M3 16 9 6H21L15 16Z", NONE),
    ("axes", "Axes", NONE, "M9 15V3M6.5 5.5 9 3l2.5 2.5M9 15H21M18.5 12.5 21 15l-2.5 2.5M9 15 3 21M3 17.5V21H6.5"),
    ("mirror", "Mirror", "M10 6V18L3 18Z", "M12 3V21M14 6V18H21Z"),
    ("linear-pattern", "Linear Pattern", "M3 14H9V20H3Z", "M3 4H9V10H3ZM14 14H20V20H14ZM14 4H20V10H14Z"),
    ("circular-pattern", "Circular Pattern", "M12 2.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 1 0 0-5Z", "M12 16.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 1 0 0-5ZM5 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 1 0 0-5ZM19 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 1 0 0-5Z"),
    ("move", "Move", NONE, "M12 3V21M3 12H21M9.5 5.5 12 3l2.5 2.5M9.5 18.5 12 21l2.5-2.5M5.5 9.5 3 12l2.5 2.5M18.5 9.5 21 12l-2.5 2.5"),
    ("scale", "Scale", "M4 13H11V20H4Z", "M4 9V4H20V20H15M12 12l5-5M13 7H17V11"),
    ("insert", "Insert", "M4 14H20V20H4Z", "M12 3V11M8.5 7.5 12 11l3.5-3.5"),
    ("joint", "Joint", "M12 9a3 3 0 1 0 0 6 3 3 0 1 0 0-6Z", "M3 12H9M15 12H21M3 7V17M21 7V17"),
    ("force", "Force", NONE, "M4 20H20M12 3V16M7.5 11.5 12 16l4.5-4.5"),
    ("moment", "Moment", NONE, "M5 16a8 8 0 1 1 14 0M19 16l1-5M19 16l-5-1.5M12 12v.1"),
    ("layers", "Layers", "M12 3 21 8 12 13 3 8Z", "M3 12l9 5 9-5M3 16l9 5 9-5"),
    ("slice", "Slice Plate", "M12 3 21 8 12 13 3 8Z", "M3 12l9 5 9-5M3 16l9 5 9-5"),
    ("wireframe", "Wireframe", NONE, "M12 3 20 7.5V16.5L12 21 4 16.5V7.5ZM4 7.5 12 12 20 7.5M12 12V21M4 16.5 12 12 20 16.5M12 12V3"),
];

/// The views, which are drawn from the parts of a cube.
const VIEWS: [(&str, &str); 8] = [
    ("top", "Top"),
    ("front", "Front"),
    ("right", "Right"),
    ("iso", "Isometric"),
    ("bottom", "Bottom"),
    ("back", "Back"),
    ("left", "Left"),
    ("iso-2", "Isometric 2"),
];

/// Names and titles of all drawings.
pub fn all() -> impl Iterator<Item = (&'static str, &'static str)> {
    VIEWS.into_iter().chain(DRAWINGS.iter().map(|d| (d.0, d.1)))
}

/// The drawing with this name, as an SVG file.
pub fn named(name: &str) -> Option<String> {
    let found = DRAWINGS.iter().find(|d| d.0 == name);
    let Some((_, _, filled, lines)) = found else {
        return view(name);
    };
    let filled = match *filled {
        "" => String::new(),
        path => format!(r##"<path d="{path}" fill="#8fbfec"/>"##),
    };
    Some(drawing(&format!(r#"{filled}<path d="{lines}"/>"#)))
}

/// The drawing with this title.
pub fn titled(title: &str) -> Option<&'static str> {
    let same = |d: &(&str, &str)| d.1.eq_ignore_ascii_case(title);
    all().find(same).map(|d| d.0)
}

/// A cube with the side that a view shows.
fn view(name: &str) -> Option<String> {
    const TOP: &str = "12,2 21,7 12,12 3,7";
    const LEFT: &str = "3,7 12,12 12,22 3,17";
    const RIGHT: &str = "12,12 21,7 21,17 12,22";
    // The far sides, seen through the cube.
    const FAR_LEFT: &str = "12,2 12,12 3,17 3,7";
    const FAR_RIGHT: &str = "12,2 21,7 21,17 12,12";
    const FAR_BOTTOM: &str = "3,17 12,12 21,17 12,22";
    const NEAR_EDGES: &str = "M3 7 12 12 21 7M12 12V22";
    const FAR_EDGES: &str = "M3 17 12 12 21 17M12 12V2";
    let (sides, edges): (&[_], _) = match name {
        "top" => (&[TOP], NEAR_EDGES),
        "front" => (&[LEFT], NEAR_EDGES),
        "right" => (&[RIGHT], NEAR_EDGES),
        "bottom" => (&[FAR_BOTTOM], FAR_EDGES),
        "left" => (&[FAR_LEFT], FAR_EDGES),
        "back" => (&[FAR_RIGHT], FAR_EDGES),
        "iso" => (&[TOP, LEFT, RIGHT], NEAR_EDGES),
        "iso-2" => (&[FAR_BOTTOM, FAR_LEFT, FAR_RIGHT], FAR_EDGES),
        _ => return None,
    };
    let sides: String = sides
        .iter()
        .zip(["#3d8bd9", "#6aaae6", "#2a6cb0"])
        .map(|(points, fill)| format!(r#"<polygon points="{points}" fill="{fill}"/>"#))
        .collect();
    Some(drawing(&format!(
        r#"{sides}<path d="M12 2 21 7V17L12 22 3 17V7Z{edges}"/>"#
    )))
}

fn drawing(content: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="#333" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{content}</svg>"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_drawing_can_be_drawn() {
        let mut names = Vec::new();
        for (name, title) in all() {
            assert!(!names.contains(&name), "{name} twice");
            names.push(name);
            assert_eq!(titled(title), Some(name), "{title} twice");
            #[cfg(windows)]
            {
                let svg = named(name).expect(name);
                let icon = rustmouse_radial::draw_icon(svg.as_bytes(), 32, false);
                assert!(icon.expect(name).iter().any(|&b| b != 0), "{name}");
            }
        }
        assert_eq!(named("something"), None);
    }
}
