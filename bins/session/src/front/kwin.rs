//! The window in front, from a script in KDE's window manager.
//!
//! KWin runs scripts that programs give it over D-Bus
//! (`org.kde.kwin.Scripting`); ours only says which window is in front. It is
//! gone when KWin ends or this program takes it out again.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use zbus::blocking::{Connection, connection};

use super::{Failure, Front, Teller};
use crate::service::News;

const SCRIPT: &str = include_str!("kwin.js");
const NAME: &str = "tidy3dmouse-front";
/// How often to look whether KWin still has the script: it may have been
/// started again.
const LOOK: Duration = Duration::from_secs(10);

/// Where the script calls.
struct Ears(Sender<Front>);

#[zbus::interface(name = "io.github.clawntl.Tidy3DMouse.Front")]
impl Ears {
    /// Everything as text: how a script's numbers arrive differs.
    fn changed(&self, pid: &str, class: &str, title: &str) {
        let _ = self.0.send(Front {
            pid: pid.parse().ok().filter(|p| *p != 0),
            class: class.into(),
            title: title.into(),
        });
    }
}

struct Script {
    bus: Connection,
    file: PathBuf,
}

impl Script {
    fn call<R>(
        &self,
        method: &str,
        body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
    ) -> zbus::Result<R>
    where
        R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
    {
        let scripting = Some("org.kde.kwin.Scripting");
        let answer =
            self.bus
                .call_method(Some("org.kde.KWin"), "/Scripting", scripting, method, body)?;
        answer.body().deserialize()
    }

    fn is_there(&self) -> zbus::Result<bool> {
        self.call("isScriptLoaded", &(NAME,))
    }

    fn load(&self) -> Result<(), Failure> {
        // One of an earlier run would call somebody who is gone.
        if self.is_there()? {
            self.call::<bool>("unloadScript", &(NAME,))?;
        }
        let id: i32 = self.call("loadScript", &(self.file.to_string_lossy(), NAME))?;
        // Plasma 6 and 5.
        let paths = [format!("/Scripting/Script{id}"), format!("/{id}")];
        let run = |path: &String| {
            let kwin = Some("org.kde.KWin");
            let script = Some("org.kde.kwin.Script");
            self.bus
                .call_method(kwin, path.as_str(), script, "run", &())
        };
        run(&paths[0]).or_else(|_| run(&paths[1]))?;
        Ok(())
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        let _ = self.call::<bool>("unloadScript", &(NAME,));
        let _ = std::fs::remove_file(&self.file);
    }
}

pub fn watch(news: &Sender<News>) -> Result<(), Failure> {
    let (tell, hear): (_, Receiver<Front>) = channel();
    let bus = connection::Builder::session()?
        .serve_at("/front", Ears(tell))?
        .build()?;
    let own = bus.unique_name().ok_or("no name on the bus")?.to_string();
    let folder = std::env::var_os("XDG_RUNTIME_DIR").ok_or("no XDG_RUNTIME_DIR")?;
    let file = PathBuf::from(folder).join("tidy3dmouse-front.js");
    std::fs::write(&file, SCRIPT.replace("OUR_NAME", &own))?;
    let script = Script { bus, file };
    script.load()?;
    tracing::info!("KDE tells which window is in front");
    let mut teller = Teller::new(news);
    loop {
        match hear.recv_timeout(LOOK) {
            Ok(front) => {
                if !teller.tell(front) {
                    return Ok(());
                }
            }
            Err(_) => {
                // Not while KWin starts.
                if let Ok(false) = script.is_there()
                    && let Err(e) = script.load()
                {
                    tracing::warn!(%e, "KDE did not take the script again");
                }
            }
        }
    }
}
