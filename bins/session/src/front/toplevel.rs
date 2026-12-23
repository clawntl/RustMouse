//! The window in front, from the protocol for panels
//! (`wlr-foreign-toplevel-management-unstable-v1`). It tells no process.

use std::collections::HashMap;
use std::sync::mpsc::Sender;

use wayland_client::backend::ObjectId;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{
    self, ZwlrForeignToplevelHandleV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{
    self, ZwlrForeignToplevelManagerV1,
};

use super::{Failure, Front, Teller};
use crate::service::News;

/// `activated` among the states of a window.
const ACTIVATED: u32 = 2;

#[derive(Default)]
struct Window {
    front: Front,
    active: bool,
}

#[derive(Default)]
struct State {
    windows: HashMap<ObjectId, Window>,
    /// What there is to tell.
    now: Option<Front>,
    finished: bool,
}

impl State {
    fn look(&mut self) {
        let active = self.windows.values().find(|w| w.active);
        self.now = Some(active.map(|w| w.front.clone()).unwrap_or_default());
    }
}

pub fn watch(news: &Sender<News>) -> Result<(), Failure> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let _manager: ZwlrForeignToplevelManagerV1 = globals.bind(&queue.handle(), 1..=3, ())?;
    tracing::info!("the desktop tells which window is in front");
    let mut state = State::default();
    let mut teller = Teller::new(news);
    while !state.finished {
        queue.blocking_dispatch(&mut state)?;
        if let Some(front) = state.now.take()
            && !teller.tell(front)
        {
            return Ok(());
        }
    }
    Err("it stopped".into())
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

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Finished = event {
            state.finished = true;
        }
    }

    event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;

        let window = state.windows.entry(handle.id()).or_default();
        match event {
            Event::Title { title } => window.front.title = title,
            Event::AppId { app_id } => window.front.class = app_id,
            Event::State { state } => {
                let mut states = state.as_chunks::<4>().0.iter();
                window.active = states.any(|s| u32::from_ne_bytes(*s) == ACTIVATED);
            }
            // What came before belongs together.
            Event::Done => state.look(),
            Event::Closed => {
                state.windows.remove(&handle.id());
                handle.destroy();
                state.look();
            }
            _ => {}
        }
    }
}
