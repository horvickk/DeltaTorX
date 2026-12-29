//! The native window is disposable. The CLI daemon owns Tor, desktop
//! integration and the tray, including when no window is open.
use crate::{Command, Profile, Snapshot};
use deltatorx_core::Phase;
use deltatorx_linux::{Client, Reply, Request};
use eframe::egui::{Context, ViewportCommand};
use std::{
    io,
    os::unix::net::UnixDatagram,
    path::Path,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};

pub fn focus(root: &Path) {
    if let Ok(s) = UnixDatagram::unbound() {
        let _ = s.send_to(&[1], root.join("window.sock"));
    }
}

pub struct Link {
    client: Client,
    changes: mpsc::Receiver<(bool, u16, Option<Profile>)>,
    pub tray: bool,
}

impl Link {
    pub fn save(&self, before: &Profile, after: &Profile) -> io::Result<()> {
        after.validate()?;
        if before != after {
            self.client.save(before, after)?;
        }
        Ok(())
    }
    pub fn poll(&mut self, cfg: &mut Profile, port: &mut u16, editing: bool) {
        // Keep the original value while a draft is open. An out-of-date
        // draft is detected by the daemon on Save.
        if editing {
            return;
        }
        while let Ok((tray, active, p)) = self.changes.try_recv() {
            self.tray = tray;
            if active != 0 {
                *port = active;
            }
            if let Some(new) = p {
                *cfg = new
            }
        }
    }
}

pub struct Connection {
    client: Client,
    initial: Reply,
    focus: UnixDatagram,
}
impl Connection {
    pub fn open(root: &Path, cfg: &Profile) -> io::Result<Option<Self>> {
        let client = Client::new()?;
        let initial = client.ensure()?;
        if initial.tray && cfg.tray && std::env::args().nth(1).as_deref() == Some("--startup") {
            return Ok(None);
        }
        let path = root.join("window.sock");
        let _ = std::fs::remove_file(&path);
        let focus = UnixDatagram::bind(path)?;
        focus.set_nonblocking(true)?;
        Ok(Some(Self {
            client,
            initial,
            focus,
        }))
    }

    pub fn attach(
        self,
        ctx: Context,
        commands: mpsc::Receiver<Command>,
        state: Arc<Mutex<Snapshot>>,
    ) -> Link {
        let (tx, changes) = mpsc::channel();
        let link = Link {
            client: self.client.clone(),
            tray: self.initial.tray,
            changes,
        };
        let root = deltatorx_linux::state_dir().unwrap();
        let mut reply = self.initial;
        *state.lock().unwrap() = reply.state.clone();
        let _ = tx.send((reply.tray, reply.port, None));
        thread::spawn(move || {
            loop {
                let ms = match reply.state.phase {
                    Phase::Connecting | Phase::Stopping => 200,
                    Phase::Online if reply.state.pinging || reply.state.measuring => 200,
                    _ => 1000,
                };
                let request = match commands.recv_timeout(Duration::from_millis(ms)) {
                    Ok(Command::Start(_)) => Request::Start,
                    Ok(Command::Stop) => Request::Stop,
                    Ok(Command::Ping) => Request::Ping,
                    Ok(Command::Inspect) => Request::Inspect,
                    Ok(Command::Exit(_)) => continue, // Save already applied the exit preference.
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => Request::Status,
                };
                if self.focus.recv(&mut [0]).is_ok() {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                let requested = !matches!(request, Request::Status);
                let next = match self.client.call(request) {
                    Ok(status) => status,
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                        ) =>
                    {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                        break;
                    }
                    Err(e) => {
                        let mut s = state.lock().unwrap();
                        s.phase = Phase::Error;
                        s.message = e.to_string();
                        ctx.request_repaint();
                        continue;
                    }
                };
                let changed = next.revision != reply.revision;
                let update = changed || next.tray != reply.tray || next.port != reply.port;
                if update {
                    let cfg = if changed {
                        deltatorx_linux::profile(&root).ok()
                    } else {
                        None
                    };
                    let _ = tx.send((next.tray, next.port, cfg));
                }
                let repaint = update
                    || requested
                    || reply.state.phase != next.state.phase
                    || reply.state.pinging != next.state.pinging
                    || reply.state.measuring != next.state.measuring
                    || reply.state.circuits != next.state.circuits;
                *state.lock().unwrap() = next.state.clone();
                reply = next;
                if repaint {
                    ctx.request_repaint();
                }
            }
        });
        link
    }
}
