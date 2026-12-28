use crate::{profile, proxy, save, sibling, state_dir, tray, Platform};
use deltatorx_core::{Command, Phase, Profile, Snapshot};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    net::Shutdown,
    os::{
        fd::AsRawFd,
        unix::{
            net::{UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::PathBuf,
    process::{Command as Process, Stdio},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
pub enum Request {
    Status,
    Start,
    Stop,
    Ping,
    Inspect,
    Save {
        before: Box<Profile>,
        after: Box<Profile>,
    },
    Quit,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Reply {
    pub state: Snapshot,
    pub port: u16,
    pub tray: bool,
    pub revision: u64,
    elapsed_ms: Option<u64>,
    error: Option<String>,
}

#[derive(Clone)]
pub struct Client {
    root: PathBuf,
}
const SOCKET: &str = "session.sock";
const TIMEOUT: Duration = Duration::from_secs(3);
const LIMIT: u64 = 4 * 1024 * 1024;

fn receive<T: serde::de::DeserializeOwned>(s: &UnixStream) -> io::Result<T> {
    if s.read_timeout()?.is_none() {
        s.set_read_timeout(Some(TIMEOUT))?;
    }
    let mut buf = Vec::new();
    s.take(LIMIT + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > LIMIT {
        return Err(io::Error::other("Oversized DeltaTorX IPC frame."));
    }
    Ok(serde_json::from_slice(&buf)?)
}
fn send(mut s: &UnixStream, data: &impl Serialize) -> io::Result<()> {
    s.set_write_timeout(Some(TIMEOUT))?;
    s.write_all(&serde_json::to_vec(data)?)?;
    s.shutdown(Shutdown::Write)
}

impl Client {
    pub fn new() -> io::Result<Self> {
        Ok(Self { root: state_dir()? })
    }
    pub fn call(&self, req: Request) -> io::Result<Reply> {
        let s = UnixStream::connect(self.root.join(SOCKET))?;
        if matches!(req, Request::Quit) {
            s.set_read_timeout(Some(Duration::from_secs(115)))?;
        }
        send(&s, &req)?;
        let mut reply: Reply = receive(&s)?;
        if let Some(msg) = reply.error {
            return Err(io::Error::other(msg));
        }
        reply.state.started = reply
            .elapsed_ms
            .and_then(|ms| Instant::now().checked_sub(Duration::from_millis(ms)));
        Ok(reply)
    }
    pub fn current(&self) -> io::Result<Option<Reply>> {
        if !self.root.join(SOCKET).try_exists()? {
            return Ok(None);
        }
        match self.call(Request::Status) {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                Ok(None)
            }
            r => r.map(Some),
        }
    }
    pub fn ensure(&self) -> io::Result<Reply> {
        if let Some(status) = self.current()? {
            return Ok(status);
        }
        let mut cmd = Process::new(sibling("deltatorx-cli")?);
        cmd.arg("--daemon")
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn().map_err(|e| {
            io::Error::other(format!(
                "Cannot launch deltatorx-cli next to the GUI ({e})."
            ))
        })?;
        // A second launcher may have won the lock. Always try the shared socket.
        for _ in 0..150 {
            thread::sleep(Duration::from_millis(40));
            if let Some(reply) = self.current()? {
                thread::spawn(move || {
                    let _ = child.wait();
                });
                return Ok(reply);
            }
            if child.try_wait()?.is_some_and(|s| !s.success()) {
                break;
            }
        }
        Err(io::Error::other("DeltaTorX service did not start. Check the state directory and desktop proxy settings."))
    }
    pub fn save(&self, before: &Profile, after: &Profile) -> io::Result<Reply> {
        self.call(Request::Save {
            before: Box::new(before.clone()),
            after: Box::new(after.clone()),
        })
    }
}

struct Service {
    state: Arc<Mutex<Snapshot>>,
    tx: mpsc::Sender<Command>,
    port: u16,
    root: PathBuf,
    revision: u64,
    stopping: bool,
}

impl Service {
    fn handle(&mut self, req: Request) -> io::Result<()> {
        let phase = self.state.lock().unwrap().phase;
        let idle = matches!(phase, Phase::Idle | Phase::Error);
        let command = match req {
            Request::Start if idle => {
                let cfg = profile(&self.root)?;
                cfg.validate()?;
                crate::tunnel::cancel_auth(false);
                self.port = cfg.port;
                *self.state.lock().unwrap() = Snapshot {
                    phase: Phase::Connecting,
                    ..Default::default()
                };
                Command::Start(cfg)
            }
            Request::Start
                if self.stopping || matches!(phase, Phase::Blocked | Phase::Stopping) =>
            {
                return Err(io::Error::other(
                    "Disconnect before starting another session.",
                ))
            }
            Request::Stop if !idle && !self.stopping => {
                crate::tunnel::cancel_auth(true);
                self.stopping = true;
                Command::Stop
            }
            Request::Inspect if phase == Phase::Online => Command::Inspect,
            Request::Ping if phase == Phase::Online => Command::Ping,
            Request::Save { before, after } => {
                save(&self.root, &before, &after)?;
                self.revision += 1;
                if phase != Phase::Online || before.exit == after.exit {
                    return Ok(());
                }
                Command::Exit(after.exit)
            }
            _ => return Ok(()),
        };
        self.tx
            .send(command)
            .map_err(|_| io::Error::other("Session worker stopped."))
    }
    fn status(&mut self, tray: bool) -> Reply {
        let mut state = self.state.lock().unwrap().clone();
        if matches!(state.phase, Phase::Idle | Phase::Error) {
            self.stopping = false;
        }
        if self.stopping {
            state.phase = Phase::Stopping;
        }
        Reply {
            elapsed_ms: state.started.map(|s| s.elapsed().as_millis() as u64),
            state,
            port: self.port,
            tray,
            revision: self.revision,
            error: None,
        }
    }
}

struct Socket(PathBuf);
impl Drop for Socket {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn serve() -> io::Result<()> {
    unsafe {
        libc::umask(0o077);
    }
    let root = state_dir()?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("session.lock"))?;
    if let Err(e) = fs2::FileExt::try_lock_exclusive(&lock) {
        return if e.kind() == io::ErrorKind::WouldBlock {
            Ok(())
        } else {
            Err(e)
        };
    }
    proxy::restore(&root)?;
    let socket = Socket(root.join(SOCKET));
    let _ = fs::remove_file(&socket.0);
    let listener = UnixListener::bind(&socket.0)?;
    let (tx, rx) = mpsc::channel();
    let state = Arc::new(Mutex::new(Snapshot::default()));
    let mut service = Service {
        state: state.clone(),
        tx,
        port: 0,
        root: root.clone(),
        revision: 0,
        stopping: false,
    };
    let mut signals =
        signal_hook::iterator::Signals::new([libc::SIGINT, libc::SIGTERM, libc::SIGHUP])?;
    thread::spawn(move || {
        if signals.forever().next().is_some() {
            let _ = Client::new().and_then(|c| c.call(Request::Quit));
        }
    });
    let engines = sibling("engines")?;
    let folder = root.clone();
    let worker = thread::spawn(move || deltatorx_core::run(Platform, engines, folder, rx, state));
    let mut tray = tray::Indicator::new();
    let mut refresh = Instant::now();
    let result = (|| -> io::Result<()> {
        loop {
            let status = service.status(tray.available());
            tray.update(status.state.phase);
            let mut fd = libc::pollfd {
                fd: listener.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            if status.state.phase == Phase::Online && Instant::now() >= refresh {
                refresh = Instant::now() + Duration::from_secs(3600);
                if profile(&root).is_ok_and(|cfg| cfg.bridge_updates)
                    && deltatorx_core::downloads::due(&root.join("bridges.checked"))
                {
                    let root = root.clone();
                    thread::spawn(move || {
                        let _ = deltatorx_core::downloads::bridges(&root, Some(status.port));
                    });
                }
            }
            // No timer while idle. Only wait for a transition if a
            // tray needs to observe one or an engine can fail asynchronously.
            let wait = match status.state.phase {
                Phase::Connecting | Phase::Stopping => 400,
                Phase::Online | Phase::Blocked => 2000,
                _ => -1,
            };
            let n = unsafe { libc::poll(&mut fd, 1, wait) };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            if worker.is_finished() {
                return Err(io::Error::other("Session worker exited."));
            }
            if n == 0 {
                continue;
            }
            let (stream, _) = listener.accept()?;
            let Ok(req) = receive::<Request>(&stream) else {
                continue;
            };
            if matches!(req, Request::Quit) {
                crate::tunnel::cancel_auth(true);
                drop(listener);
                drop(socket);
                drop(service);
                worker
                    .join()
                    .map_err(|_| io::Error::other("Session worker failed."))?;
                proxy::restore(&root)?;
                let _ = send(&stream, &Reply::default());
                return Ok(());
            }
            let error = service.handle(req).err().map(|e| e.to_string());
            let mut reply = service.status(tray.available());
            reply.error = error;
            let _ = send(&stream, &reply);
        }
    })();
    drop(lock);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn one_worker_and_conflict_safe_profile_edits() {
        let root = std::env::temp_dir().join(format!("DTX profile-{}", std::process::id()));
        crate::private(&root).unwrap();
        assert_eq!(root.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        let (tx, rx) = mpsc::channel();
        let state = Arc::new(Mutex::new(Snapshot::default()));
        let mut service = Service {
            tx,
            root: root.clone(),
            state: state.clone(),
            revision: 0,
            port: 0,
            stopping: false,
        };
        let saved = profile(&root).unwrap();
        assert_eq!(saved.mode, deltatorx_core::Mode::Socks);
        service.handle(Request::Start).unwrap();
        service.handle(Request::Start).unwrap();
        assert!(matches!(rx.try_recv(), Ok(Command::Start(_))));
        assert!(rx.try_recv().is_err());
        let next = Profile {
            port: 9966,
            exit: "NL".into(),
            ..saved.clone()
        };
        let save_request = || Request::Save {
            before: Box::new(saved.clone()),
            after: Box::new(next.clone()),
        };
        state.lock().unwrap().phase = Phase::Online;
        service.handle(save_request()).unwrap();
        assert_eq!(profile(&root).unwrap(), next);
        assert!(service.handle(save_request()).is_err());
        assert_eq!(service.status(false).port, saved.port);
        assert!(matches!(rx.try_recv(),Ok(Command::Exit(c)) if c=="NL"));
        service.handle(Request::Stop).unwrap();
        service.handle(Request::Stop).unwrap();
        assert!(service.handle(Request::Start).is_err());
        assert_eq!(service.status(true).state.phase, Phase::Stopping);
        assert!(matches!(rx.try_recv(), Ok(Command::Stop)));
        assert!(rx.try_recv().is_err());
        state.lock().unwrap().phase = Phase::Idle;
        assert_eq!(service.status(false).state.phase, Phase::Idle);
        service.handle(Request::Start).unwrap();
        assert!(matches!(rx.try_recv(),Ok(Command::Start(c)) if c.port==9966));
        fs::remove_dir_all(root).unwrap();
    }
}
