//! The icon in the panel (`StatusNotifierItem`: KDE and most others; GNOME
//! only with an extension).

use std::sync::mpsc::Sender;

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::StandardItem;
use ksni::{MenuItem, ToolTip};
use rmservice::input::Input;

use crate::service::{self, News};

/// The name of our icon in the desktop's theme, which the packages put there.
const ICON: &str = "tidy3dmouse-settings";

struct Icon {
    device: Option<String>,
    news: Sender<News>,
}

fn state(device: Option<&str>) -> String {
    device.unwrap_or("No 3D mouse is connected").into()
}

impl ksni::Tray for Icon {
    fn id(&self) -> String {
        "tidy3dmouse".into()
    }

    fn title(&self) -> String {
        "Tidy3DMouse".into()
    }

    fn icon_name(&self) -> String {
        ICON.into()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: "Tidy3DMouse".into(),
            description: state(self.device.as_deref()),
            ..ToolTip::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        service::open_settings();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let device = StandardItem {
            label: state(self.device.as_deref()),
            enabled: false,
            ..StandardItem::default()
        };
        let settings = StandardItem {
            label: "Settings".into(),
            icon_name: "configure".into(),
            activate: Box::new(|_: &mut Self| service::open_settings()),
            ..StandardItem::default()
        };
        let quit = StandardItem {
            label: "Quit".into(),
            icon_name: "application-exit".into(),
            activate: Box::new(|t: &mut Self| drop(t.news.send(Input::Quit.into()))),
            ..StandardItem::default()
        };
        let line = MenuItem::Separator;
        vec![device.into(), line, settings.into(), quit.into()]
    }
}

/// The icon. It goes when this is dropped.
pub struct Tray {
    handle: Handle<Icon>,
    device: Option<String>,
}

impl Tray {
    /// Shows the icon, also in a panel that comes later.
    pub fn start(news: Sender<News>) -> Result<Self, ksni::Error> {
        let icon = Icon { device: None, news };
        let handle = icon.assume_sni_available(true).spawn()?;
        Ok(Self {
            handle,
            device: None,
        })
    }

    /// Says which device is connected.
    pub fn show_device(&mut self, name: Option<&str>) {
        if self.device.as_deref() != name {
            self.device = name.map(Into::into);
            let device = self.device.clone();
            self.handle.update(|icon| icon.device = device);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.handle.shutdown().wait();
    }
}
