//! The menu as a layer of Wayland above all windows.
//!
//! A program cannot ask Wayland where the pointer is. So an invisible layer
//! covers each screen, and the one that the pointer is on says where. The menu
//! is a part of that layer.

use std::fs::File;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_compositor::WlCompositor,
    wl_output::{self, WlOutput},
    wl_pointer::{self, WlPointer},
    wl_region::WlRegion,
    wl_registry::{self, WlRegistry},
    wl_seat::{self, WlSeat},
    wl_shm::{self, WlShm},
    wl_shm_pool::WlShmPool,
    wl_subcompositor::WlSubcompositor,
    wl_subsurface::WlSubsurface,
    wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{
    Shape, WpCursorShapeDeviceV1,
};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::{
    Layer, ZwlrLayerShellV1,
};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::{
    self, Anchor, ZwlrLayerSurfaceV1,
};

use super::{FRAME, Failure, Frames, Outcome};
use crate::look::Theme;
use crate::soft::fade;
use crate::{Control, MARGIN, Menu, OUTER};

/// How long the pointer may take to show up on a layer.
const POINTER: Duration = Duration::from_millis(400);
/// The left mouse button (`BTN_LEFT`).
const LEFT: u32 = 0x110;

/// A screen, and the layer over it.
struct Screen {
    surface: Option<WlSurface>,
    layer: Option<ZwlrLayerSurfaceV1>,
    viewport: Option<WpViewport>,
    /// In the units of the desktop.
    size: (i32, i32),
    /// Pixels per unit.
    scale: f32,
    /// More exactly, if the desktop says it.
    exact: Option<f32>,
}

/// What came from the desktop.
#[derive(Default)]
struct State {
    screens: Vec<Screen>,
    pointer: Option<WlPointer>,
    cursors: Option<WpCursorShapeManagerV1>,
    cursor: Option<WpCursorShapeDeviceV1>,
    /// The screen that the pointer is on, and where.
    at: Option<(usize, f32, f32)>,
    /// Buttons that went down or up.
    clicks: Vec<(u32, bool)>,
    /// The buffers that the desktop still reads.
    busy: [bool; 3],
    closed: bool,
    /// For the buffers that cover the screens.
    empty: Option<WlBuffer>,
}

/// The connection to a desktop that has layers.
pub struct Shell {
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
    compositor: WlCompositor,
    parts: WlSubcompositor,
    shm: WlShm,
    viewporter: WpViewporter,
}

impl Shell {
    /// `None` if the desktop has no layers.
    pub fn connect() -> Result<Option<Self>, Failure> {
        let Ok(connection) = Connection::connect_to_env() else {
            return Ok(None);
        };
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let q = queue.handle();
        let Ok(layers) = globals.bind::<ZwlrLayerShellV1, _, _>(&q, 1..=4, ()) else {
            return Ok(None);
        };
        let Ok(viewporter) = globals.bind::<WpViewporter, _, _>(&q, 1..=1, ()) else {
            return Ok(None);
        };
        let compositor: WlCompositor = globals.bind(&q, 4..=6, ())?;
        let parts: WlSubcompositor = globals.bind(&q, 1..=1, ())?;
        let shm: WlShm = globals.bind(&q, 1..=1, ())?;
        let _seat: WlSeat = globals.bind(&q, 1..=5, ())?;
        let fractions: Option<WpFractionalScaleManagerV1> = globals.bind(&q, 1..=1, ()).ok();
        let mut state = State {
            cursors: globals.bind(&q, 1..=1, ()).ok(),
            ..State::default()
        };
        // One pixel, stretched over the screen.
        let file = memory(4)?;
        let pool = shm.create_pool(file.as_fd(), 4, &q, ());
        let empty = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, &q, usize::MAX);
        pool.destroy();
        state.empty = Some(empty);
        for global in globals.contents().clone_list() {
            if global.interface != "wl_output" {
                continue;
            }
            let i = state.screens.len();
            let version = global.version.min(3);
            let output: WlOutput = globals.registry().bind(global.name, version, &q, i);
            let surface = compositor.create_surface(&q, ());
            if let Some(fractions) = &fractions {
                fractions.get_fractional_scale(&surface, &q, i);
            }
            let viewport = viewporter.get_viewport(&surface, &q, ());
            let layer = layers.get_layer_surface(
                &surface,
                Some(&output),
                Layer::Overlay,
                "tidy3dmouse-menu".into(),
                &q,
                i,
            );
            // Over panels too. The keyboard stays where it is.
            layer.set_anchor(Anchor::all());
            layer.set_exclusive_zone(-1);
            surface.commit();
            state.screens.push(Screen {
                surface: Some(surface),
                layer: Some(layer),
                viewport: Some(viewport),
                size: (0, 0),
                scale: 1.0,
                exact: None,
            });
        }
        queue.roundtrip(&mut state)?;
        Ok(Some(Self {
            connection,
            queue,
            state,
            compositor,
            parts,
            shm,
            viewporter,
        }))
    }

    /// Takes what the desktop sent, and waits a moment for it.
    fn turn(&mut self) -> Result<(), Failure> {
        self.queue.dispatch_pending(&mut self.state)?;
        self.connection.flush()?;
        if let Some(guard) = self.connection.prepare_read() {
            let mut files = [PollFd::new(&self.connection, PollFlags::IN)];
            let wait = Timespec {
                tv_sec: 0,
                tv_nsec: FRAME.as_nanos() as _,
            };
            // Interrupted: the next turn looks again.
            if poll(&mut files, Some(&wait)).unwrap_or(0) > 0 {
                guard.read()?;
            }
        }
        self.queue.dispatch_pending(&mut self.state)?;
        Ok(())
    }

    pub fn run(mut self, menu: Menu, theme: Theme, control: &Control) -> Result<Outcome, Failure> {
        let q = self.queue.handle();
        let start = Instant::now();
        // The pointer may come before the desktop says how large its things
        // are.
        while self.state.at.is_none() && start.elapsed() < POINTER {
            self.turn()?;
        }
        let there = |s: &Screen| s.size.0 > 0;
        let (on, x, y) = match self.state.at {
            Some(at) => at,
            None => {
                let first = self.state.screens.iter().position(there);
                let first = first.ok_or("no screen shows the menu")?;
                let size = self.state.screens[first].size;
                (first, size.0 as f32 / 2.0, size.1 as f32 / 2.0)
            }
        };
        let screen = &self.state.screens[on];
        let scale = screen.exact.unwrap_or(screen.scale);
        let size = screen.size;
        let parent = screen.surface.clone().ok_or("the screen is gone")?;
        let mut frames = Frames::new(menu, theme, scale)?;

        // The whole ring stays on the screen.
        let fit = |v: f32, high: i32| v.min(high as f32 - OUTER).max(OUTER).round();
        let middle = (fit(x, size.0), fit(y, size.1));
        let half = OUTER + MARGIN;
        let surface = self.compositor.create_surface(&q, ());
        let part = self.parts.get_subsurface(&surface, &parent, &q, ());
        part.set_position((middle.0 - half) as i32, (middle.1 - half) as i32);
        part.set_desync();
        let none = self.compositor.create_region(&q, ());
        // What the pointer does goes to the layer below.
        surface.set_input_region(Some(&none));
        let viewport = self.viewporter.get_viewport(&surface, &q, ());
        let side = (2.0 * half) as i32;
        viewport.set_destination(side, side);
        parent.commit();

        let pixels = frames.size();
        let one = (pixels * pixels * 4) as usize;
        let file = memory(3 * one as u64)?;
        let pool = self.shm.create_pool(file.as_fd(), 3 * one as i32, &q, ());
        let buffers = [0, 1, 2].map(|i| {
            let format = wl_shm::Format::Argb8888;
            let at = i as i32 * one as i32;
            pool.create_buffer(at, pixels, pixels, pixels * 4, format, &q, i)
        });

        let show = move |shell: &mut Self, frames: &Frames, alpha: f32| -> Result<(), Failure> {
            while shell.state.busy.iter().all(|b| *b) {
                shell.turn()?;
                if shell.state.closed {
                    return Err("the desktop took the menu away".into());
                }
            }
            let free = shell.state.busy.iter().position(|b| !b).unwrap_or(0);
            let (mut picture, _) = frames.canvas.picture();
            fade(&mut picture, alpha);
            file.write_all_at(&picture, (free * one) as u64)?;
            shell.state.busy[free] = true;
            surface.attach(Some(&buffers[free]), 0, 0);
            surface.damage_buffer(0, 0, pixels, pixels);
            surface.commit();
            shell.connection.flush()?;
            Ok(())
        };

        let mut down = false;
        let choice = loop {
            let from = |(i, x, y): (usize, f32, f32)| {
                (i == on).then_some(((x - middle.0) * scale, (y - middle.1) * scale))
            };
            let pointer = self.state.at.and_then(from);
            if let Some(alpha) = frames.step(pointer) {
                show(&mut self, &frames, alpha)?;
            }
            let mut choice = frames.key(control);
            let inside = pointer.is_some_and(|(x, y)| x.hypot(y) <= OUTER * scale);
            let over = frames.hover.is_some() || inside;
            for (button, pressed) in std::mem::take(&mut self.state.clicks) {
                match (button, pressed) {
                    (LEFT, true) if over => down = true,
                    (_, true) => choice = Some(None),
                    (LEFT, false) if down => choice = Some(frames.hover),
                    _ => {}
                }
            }
            if self.state.closed {
                choice = Some(None);
            }
            if let Some(choice) = choice {
                break choice;
            }
            self.turn()?;
        };
        // What the choice does may be a click right here.
        for screen in &self.state.screens {
            if let Some(surface) = &screen.surface {
                surface.set_input_region(Some(&none));
                surface.commit();
            }
        }
        self.queue.roundtrip(&mut self.state)?;
        // The connection takes the layers with it.
        let leave = move || frames.leave(|frames, alpha| show(&mut self, frames, alpha));
        Ok((choice, Box::new(leave)))
    }
}

/// Memory to share with the desktop.
fn memory(size: u64) -> Result<File, Failure> {
    let flags = rustix::fs::MemfdFlags::CLOEXEC;
    let file = File::from(rustix::fs::memfd_create("tidy3dmouse-menu", flags)?);
    file.set_len(size)?;
    Ok(file)
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlOutput, usize> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (wl_output::Event::Scale { factor }, Some(s)) = (event, state.screens.get_mut(*i)) {
            s.scale = factor.max(1) as f32;
        }
    }
}

impl Dispatch<WpFractionalScaleV1, usize> for State {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && let Some(s) = state.screens.get_mut(*i)
        {
            s.exact = Some(scale.max(60) as f32 / 120.0);
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, usize> for State {
    fn event(
        state: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(s) = state.screens.get_mut(*i) else {
            return;
        };
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                s.size = (width.max(1) as i32, height.max(1) as i32);
                if let (Some(surface), Some(viewport)) = (&s.surface, &s.viewport) {
                    viewport.set_destination(s.size.0, s.size.1);
                    surface.attach(state.empty.as_ref(), 0, 0);
                    surface.damage(0, 0, s.size.0, s.size.1);
                    surface.commit();
                }
            }
            zwlr_layer_surface_v1::Event::Closed => {
                // The screen is gone, for one.
                (s.size, s.layer, s.viewport, s.surface) = ((0, 0), None, None, None);
                state.closed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<WlBuffer, usize> for State {
    fn event(
        state: &mut Self,
        _: &WlBuffer,
        event: wl_buffer::Event,
        i: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (wl_buffer::Event::Release, Some(busy)) = (event, state.busy.get_mut(*i)) {
            *busy = false;
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(has),
        } = event
            && has.contains(wl_seat::Capability::Pointer)
            && state.pointer.is_none()
        {
            let pointer = seat.get_pointer(q, ());
            let cursors = state.cursors.as_ref();
            state.cursor = cursors.map(|c| c.get_pointer(&pointer, q, ()));
            state.pointer = Some(pointer);
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                if let Some(cursor) = &state.cursor {
                    cursor.set_shape(serial, Shape::Default);
                }
                let is = |s: &Screen| s.surface.as_ref() == Some(&surface);
                let on = state.screens.iter().position(is);
                state.at = on.map(|i| (i, surface_x as f32, surface_y as f32));
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                if let Some((_, x, y)) = &mut state.at {
                    (*x, *y) = (surface_x as f32, surface_y as f32);
                }
            }
            wl_pointer::Event::Button {
                button,
                state: pressed,
                ..
            } => {
                let pressed = pressed == WEnum::Value(wl_pointer::ButtonState::Pressed);
                state.clicks.push((button, pressed));
            }
            _ => {}
        }
    }
}

delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlSubcompositor);
delegate_noop!(State: WlSubsurface);
delegate_noop!(State: WlRegion);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: WpFractionalScaleManagerV1);
delegate_noop!(State: WpCursorShapeManagerV1);
delegate_noop!(State: WpCursorShapeDeviceV1);
delegate_noop!(State: ZwlrLayerShellV1);
