//! The menu as a window of X11 that no window manager touches.

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::{FRAME, Failure, Frames, Outcome};
use crate::look::Theme;
use crate::soft::fade;
use crate::{Control, Menu, OUTER};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_ACTIVE_WINDOW,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_POPUP_MENU,
    }
}

const ESCAPE: u32 = 0xFF1B;

struct Screen {
    x: RustConnection,
    root: u32,
    atoms: Atoms,
}

/// The menu's window.
struct Window {
    screen: Screen,
    id: u32,
    gc: u32,
    /// The compositor blends it with what is below.
    blends: bool,
}

impl Window {
    /// Puts what was drawn last on the screen.
    fn show(&self, frames: &Frames, alpha: f32) -> Result<(), Failure> {
        let (mut pixels, size) = frames.canvas.picture();
        // Without a compositor there is only there or not there.
        if self.blends {
            fade(&mut pixels, alpha);
        }
        let row = size * 4;
        let most = self.screen.x.maximum_request_bytes() - 64;
        let mut y = 0;
        for part in pixels.chunks(row * (most / row).max(1)) {
            let rows = part.len() / row;
            let (w, h) = (size as u16, rows as u16);
            let format = ImageFormat::Z_PIXMAP;
            self.screen
                .x
                .put_image(format, self.id, self.gc, w, h, 0, y, 0, 32, part)?;
            y += rows as i16;
        }
        // Waits, so that frames do not pile up.
        self.screen.x.sync()?;
        Ok(())
    }
}

/// The scale of the desktop: pixels per unit at 96 dpi.
fn scale(x: &RustConnection) -> f32 {
    let database = x11rb::resource_manager::new_from_default(x).ok();
    let dpi = database.and_then(|d| d.get_value::<f32>("Xft.dpi", "").ok()?);
    (dpi.unwrap_or(96.0) / 96.0).clamp(0.5, 4.0)
}

/// The monitor at a point: its left, top, right and bottom.
fn monitor(screen: &Screen, at: (i32, i32)) -> Option<[i32; 4]> {
    let all = screen.x.randr_get_monitors(screen.root, true).ok()?;
    let all = all.reply().ok()?.monitors;
    let all = all.iter().map(|m| {
        let (x, y) = (i32::from(m.x), i32::from(m.y));
        [x, y, x + i32::from(m.width), y + i32::from(m.height)]
    });
    let inside = |m: &[i32; 4]| (m[0]..m[2]).contains(&at.0) && (m[1]..m[3]).contains(&at.1);
    all.into_iter().find(inside)
}

/// The key codes that are Escape.
fn escapes(x: &RustConnection) -> Result<Vec<u8>, Failure> {
    let (low, high) = (x.setup().min_keycode, x.setup().max_keycode);
    let map = x.get_keyboard_mapping(low, high - low + 1)?.reply()?;
    let keys = map
        .keysyms
        .chunks(usize::from(map.keysyms_per_keycode).max(1));
    let is = |(i, syms): (usize, &[u32])| syms.contains(&ESCAPE).then(|| low + i as u8);
    Ok(keys.enumerate().filter_map(is).collect())
}

fn front(screen: &Screen) -> Option<u32> {
    let atom = screen.atoms._NET_ACTIVE_WINDOW;
    let get = screen
        .x
        .get_property(false, screen.root, atom, AtomEnum::ANY, 0, 1);
    get.ok()?.reply().ok()?.value32()?.next()
}

pub fn run(menu: Menu, theme: Theme, control: &Control) -> Result<Outcome, Failure> {
    let (x, number) = x11rb::connect(None)?;
    let root = &x.setup().roots[number];
    let id = root.root;
    let visual = root.allowed_depths.iter().find(|d| d.depth == 32);
    let visual = visual.and_then(|d| {
        let mut all = d.visuals.iter();
        all.find(|v| v.class == VisualClass::TRUE_COLOR && v.red_mask == 0xFF_0000)
    });
    let visual = visual.ok_or("the screen has no transparency")?.visual_id;
    let size = [root.width_in_pixels, root.height_in_pixels].map(i32::from);
    let atoms = Atoms::new(&x)?.reply()?;
    let screen = Screen { x, root: id, atoms };
    let x = &screen.x;

    let mut frames = Frames::new(menu, theme, scale(x))?;
    let pointer = x.query_pointer(screen.root)?.reply()?;
    let pointer = (i32::from(pointer.root_x), i32::from(pointer.root_y));
    let [left, top, right, bottom] = monitor(&screen, pointer).unwrap_or([0, 0, size[0], size[1]]);
    // The whole ring stays on the monitor.
    let ring = (OUTER * frames.scale) as i32;
    let fit = |v: i32, low: i32, high: i32| v.min(high - ring).max(low + ring);
    let middle = (fit(pointer.0, left, right), fit(pointer.1, top, bottom));
    let half = frames.half() as i32;
    let side = frames.size() as u16;

    let manager = format!("_NET_WM_CM_S{number}");
    let manager = x.intern_atom(false, manager.as_bytes())?.reply()?.atom;
    let blends = x.get_selection_owner(manager)?.reply()?.owner != x11rb::NONE;
    let colours = x.generate_id()?;
    x.create_colormap(ColormapAlloc::NONE, colours, screen.root, visual)?;
    let window = x.generate_id()?;
    let events = EventMask::EXPOSURE;
    let settings = CreateWindowAux::new()
        .background_pixel(0)
        .border_pixel(0)
        .override_redirect(1)
        .colormap(colours)
        .event_mask(events);
    x.create_window(
        32,
        window,
        screen.root,
        (middle.0 - half) as i16,
        (middle.1 - half) as i16,
        side,
        side,
        0,
        WindowClass::INPUT_OUTPUT,
        visual,
        &settings,
    )?
    .check()?;
    x.change_property8(
        PropMode::REPLACE,
        window,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        b"Tidy3DMouse",
    )?;
    let kind = [screen.atoms._NET_WM_WINDOW_TYPE_POPUP_MENU];
    x.change_property32(
        PropMode::REPLACE,
        window,
        screen.atoms._NET_WM_WINDOW_TYPE,
        AtomEnum::ATOM,
        &kind,
    )?;
    if !blends {
        // Only the ring, without its shadow.
        let radius = ring as f32;
        let rows: Vec<Rectangle> = (0..i32::from(side))
            .filter_map(|y| {
                let up = (y - half) as f32 + 0.5;
                let wide = (radius * radius - up * up).max(0.0).sqrt() as i32;
                (wide > 0).then_some(Rectangle {
                    x: (half - wide) as i16,
                    y: y as i16,
                    width: 2 * wide as u16,
                    height: 1,
                })
            })
            .collect();
        let order = ClipOrdering::Y_SORTED;
        x.shape_rectangles(SO::SET, SK::BOUNDING, order, window, 0, 0, &rows)?;
    }
    let gc = x.generate_id()?;
    x.create_gc(gc, window, &CreateGCAux::new())?;
    let at_start = front(&screen);
    x.map_window(window)?;

    // Clicks anywhere come here, and so does Escape.
    let buttons = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE;
    let asynchronous = GrabMode::ASYNC;
    let grabbed = x.grab_pointer(
        false,
        window,
        buttons,
        asynchronous,
        asynchronous,
        x11rb::NONE,
        x11rb::NONE,
        x11rb::CURRENT_TIME,
    )?;
    if grabbed.reply()?.status != GrabStatus::SUCCESS {
        tracing::warn!("another program holds the mouse; clicks do not reach the menu");
    }
    let escapes = escapes(x)?;
    for &key in &escapes {
        // Another program may have it. Then it does not close the menu.
        x.grab_key(
            false,
            screen.root,
            ModMask::ANY,
            key,
            asynchronous,
            asynchronous,
        )?
        .ignore_error();
    }

    let window = Window {
        screen,
        id: window,
        gc,
        blends,
    };
    let x = &window.screen.x;
    let mut down = false;
    let mut exposed = false;
    let mut rounds = 0u32;
    let choice = loop {
        let pointer = x.query_pointer(window.screen.root)?.reply()?;
        let from = |v: i16, middle: i32| (i32::from(v) - middle) as f32;
        let pointer = (
            from(pointer.root_x, middle.0),
            from(pointer.root_y, middle.1),
        );
        let drawn = frames.step(Some(pointer));
        if drawn.is_some() || exposed {
            window.show(&frames, drawn.unwrap_or(1.0))?;
        }
        exposed = false;
        let mut choice = frames.key(control);
        while let Some(event) = x.poll_for_event()? {
            let over = frames.hover.is_some() || pointer.0.hypot(pointer.1) <= ring as f32;
            match event {
                Event::Expose(_) => exposed = true,
                Event::ButtonPress(b) if b.detail == 1 && over => down = true,
                // The wheel does nothing.
                Event::ButtonPress(b) if (4..=7).contains(&b.detail) => {}
                Event::ButtonPress(_) => choice = Some(None),
                Event::ButtonRelease(b) if b.detail == 1 && down => choice = Some(frames.hover),
                Event::KeyPress(_) => choice = Some(None),
                _ => {}
            }
        }
        rounds += 1;
        if rounds % 10 == 0 && front(&window.screen) != at_start {
            choice = Some(None);
        }
        if let Some(choice) = choice {
            break choice;
        }
        std::thread::sleep(FRAME);
    };
    // What the choice does may be a click right here, or Escape.
    x.ungrab_pointer(x11rb::CURRENT_TIME)?;
    for key in escapes {
        x.ungrab_key(key, window.screen.root, ModMask::ANY)?;
    }
    let order = ClipOrdering::UNSORTED;
    x.shape_rectangles(SO::SET, SK::INPUT, order, window.id, 0, 0, &[])?;
    x.sync()?;
    // The connection takes the window with it.
    let leave = move || {
        if window.blends {
            frames.leave(|frames, alpha| window.show(frames, alpha));
        }
    };
    Ok((choice, Box::new(leave)))
}
