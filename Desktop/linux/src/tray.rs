use crate::{sibling, Client, Request};
use deltatorx_core::Phase;
use ksni::{
    blocking::{Handle, TrayMethods},
    menu::StandardItem,
    MenuItem,
};
use std::{
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
};
#[path = "../../client/src/icon.rs"]
mod icon;

struct Tray {
    phase: Phase,
    available: Arc<AtomicBool>,
}
fn launch() {
    if let Ok(path) = sibling("deltatorx") {
        if let Ok(mut child) = Command::new(path).spawn() {
            thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}
fn request(req: Request) {
    thread::spawn(move || {
        let _ = Client::new().and_then(|c| c.call(req));
    });
}
impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "io.horvickk.DeltaTorX".into()
    }
    fn title(&self) -> String {
        format!("DeltaTorX · {:?}", self.phase)
    }
    fn watcher_online(&self) {
        self.available.store(true, Ordering::Relaxed)
    }
    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        self.available.store(false, Ordering::Relaxed);
        true
    }
    fn activate(&mut self, _: i32, _: i32) {
        launch();
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let mut data = icon::rgba();
        for px in data.as_chunks_mut::<4>().0 {
            px.rotate_right(1)
        }
        vec![ksni::Icon {
            width: 64,
            height: 64,
            data,
        }]
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let idle = matches!(self.phase, Phase::Idle | Phase::Error);
        vec![
            StandardItem {
                label: self.title(),
                enabled: false,
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Open DeltaTorX".into(),
                enabled: sibling("deltatorx").is_ok_and(|p| p.is_file()),
                activate: Box::new(|_| launch()),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: if idle { "Connect" } else { "Disconnect" }.into(),
                activate: Box::new(move |_| {
                    request(if idle { Request::Start } else { Request::Stop })
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|_| request(Request::Quit)),
                ..Default::default()
            }
            .into(),
        ]
    }
}
pub struct Indicator {
    handle: Option<Handle<Tray>>,
    available: Arc<AtomicBool>,
    phase: Phase,
}
impl Indicator {
    pub fn new() -> Self {
        let available = Arc::new(AtomicBool::new(true));
        let phase = Phase::Idle;
        let handle = if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
            Tray {
                available: available.clone(),
                phase,
            }
            .assume_sni_available(true)
            .spawn()
            .ok()
        } else {
            None
        };
        Self {
            handle,
            available,
            phase,
        }
    }
    pub fn available(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| !h.is_closed())
            && self.available.load(Ordering::Relaxed)
    }
    pub fn update(&mut self, phase: Phase) {
        if self.phase != phase {
            self.phase = phase;
            if let Some(h) = &self.handle {
                h.update(|t| t.phase = phase);
            }
        }
    }
}
