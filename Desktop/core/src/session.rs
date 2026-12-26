use crate::{control::Control, invalid, ping, profile::torrc, route, Mode, Profile, Transport};
use std::fs;
use std::io;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Stdio};
use std::sync::{
    mpsc::{self, Receiver, RecvTimeoutError},
    Arc, Mutex,
};
use std::thread;
use std::time::{Duration, Instant};

/// Side effects are platform adapters. Returning the guard drops all OS-specific
/// state when a connection fails or when the user closes the window.
pub trait Host: Send + 'static {
    fn prepare(&self, command: &mut Process);
    fn supervise(&self, process: &Child) -> io::Result<Box<dyn Send>>;
    fn proxy(&self, state: &Path, port: u16) -> io::Result<Box<dyn Send>>;
    fn check_mode(&self, mode: Mode) -> io::Result<()>;
}

pub enum Command {
    Start(Profile),
    Ping,
    Stop,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Connecting,
    Online,
    Stopping,
    Error,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub phase: Phase,
    pub message: String,
    pub candidates: Vec<(Transport, u8)>,
    pub transport: Option<Transport>,
    pub started: Option<Instant>,
    pub ping_ms: Option<u64>,
    pub measuring: bool,
    pub read: u64,
    pub written: u64,
}

type Status = Arc<Mutex<Snapshot>>;
const SECOND: Duration = Duration::from_secs(1);

fn launch(host: &impl Host, exe: &Path, cwd: &Path, args: &[&str]) -> io::Result<ProcessGuard> {
    let mut command = Process::new(exe);
    command
        .current_dir(cwd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if std::env::var_os("DTX_TEST_WINDOWS_TUN").is_some() && exe.ends_with("sing-box.exe") {
        command.stderr(Stdio::inherit());
    }
    host.prepare(&mut command);
    let child = command.spawn().map_err(|e| {
        io::Error::other(format!(
            "Cannot start {} ({e}). Extract the entire ZIP.",
            exe.file_name().unwrap_or_default().to_string_lossy()
        ))
    })?;
    let mut guard = ProcessGuard { child, group: None };
    guard.group = Some(host.supervise(&guard.child)?);
    Ok(guard)
}

struct ProcessGuard {
    child: Child,
    group: Option<Box<dyn Send>>,
}
impl Drop for ProcessGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Attempt {
    kind: Transport,
    process: ProcessGuard,
    dir: PathBuf,
    control: Option<Control>,
    percent: u8,
}

fn engine(engines: &Path, name: &str) -> PathBuf {
    engines.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

fn configure(cfg: &Profile, kind: Transport, engines: &Path, root: &Path) -> io::Result<PathBuf> {
    let dir = root.join(format!("{kind:?}"));
    fs::create_dir_all(&dir)?;
    for item in ["control.port", "control.cookie"] {
        if let Err(e) = fs::remove_file(dir.join(item)) {
            if e.kind() != io::ErrorKind::NotFound {
                return Err(e);
            }
        }
    }
    let bridges = match kind {
        Transport::Obfs4 | Transport::WebTunnel | Transport::Snowflake => fs::read_to_string(
            engines.join(format!("bridges/{}.txt", kind.label().to_lowercase())),
        )?,
        _ => String::new(),
    };
    fs::write(dir.join("torrc"), torrc(cfg, kind, &dir, &bridges)?)?;
    Ok(dir)
}

impl Attempt {
    fn start(
        host: &impl Host,
        cfg: &Profile,
        kind: Transport,
        engines: &Path,
        root: &Path,
        offline: bool,
    ) -> io::Result<Self> {
        let dir = configure(cfg, kind, engines, root)?;
        let torrc = dir.join("torrc");
        let file = torrc
            .to_str()
            .ok_or_else(|| invalid("Invalid profile path."))?;
        let mut args = vec!["-f", file];
        if offline {
            args.extend_from_slice(&["--DisableNetwork", "1"]);
        }
        let process = launch(host, &engine(engines, "tor/tor"), engines, &args)?;
        Ok(Self {
            kind,
            process,
            dir,
            control: None,
            percent: 0,
        })
    }

    fn poll(&mut self) -> io::Result<()> {
        if self.process.child.try_wait()?.is_some() {
            return Err(io::Error::other(format!(
                "{} exited. Check the bridge and engine files.",
                self.kind.label()
            )));
        }
        if self.control.is_none() {
            if !self.dir.join("control.port").exists() || !self.dir.join("control.cookie").exists()
            {
                return Ok(());
            }
            self.control = Some(Control::open(&self.dir)?);
        }
        self.percent = self.control.as_mut().unwrap().progress()?;
        Ok(())
    }
}

fn stopped(commands: &Receiver<Command>, timeout: Duration) -> bool {
    matches!(
        commands.recv_timeout(timeout),
        Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected)
    )
}

fn wait_for_proxy(process: &mut ProcessGuard, port: u16) -> io::Result<()> {
    for _ in 0..100 {
        if process.child.try_wait()?.is_some() {
            return Err(io::Error::other(
                "Routing engine stopped. Check the local port and tunnel permissions.",
            ));
        }
        if TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(50))
            .is_ok()
        {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    Err(io::Error::other("The local proxy did not start in time."))
}

fn session(
    host: &impl Host,
    engines: &Path,
    root: &Path,
    cfg: Profile,
    commands: &Receiver<Command>,
    state: &Status,
) -> io::Result<()> {
    cfg.validate()?;
    host.check_mode(cfg.mode)?;
    let reservation = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, cfg.port))
        .map_err(|_| invalid(format!("Port {} is busy. Change it in Settings.", cfg.port)))?;
    let mut attempts = Vec::new();
    let mut failure = invalid("No available transports.");
    for kind in cfg.transport.candidates() {
        match Attempt::start(host, &cfg, kind, engines, root, false) {
            Ok(a) => attempts.push(a),
            Err(e) => failure = e,
        }
    }
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut winner = loop {
        if stopped(commands, Duration::from_millis(350)) {
            return Ok(());
        }
        attempts.retain_mut(|a| match a.poll() {
            Ok(()) => true,
            Err(e) => {
                failure = e;
                false
            }
        });
        if attempts.is_empty() {
            return Err(failure);
        }
        state.lock().unwrap().candidates = attempts.iter().map(|a| (a.kind, a.percent)).collect();
        if let Some(i) = attempts.iter().position(|a| a.percent == 100) {
            break attempts.swap_remove(i);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(
                "No circuit after 3 minutes. Try a different bridge.",
            ));
        }
    };
    drop(attempts);
    let ctl = winner.control.as_mut().unwrap();
    let port = ctl.socks()?;
    let routing = route::configuration(&cfg, port, engines)?;
    fs::write(root.join("route.json"), serde_json::to_vec(&routing)?)?;
    drop(reservation);
    let mut router = launch(
        host,
        &engine(engines, "sing-box"),
        root,
        &["run", "-c", "route.json"],
    )?;
    wait_for_proxy(&mut router, cfg.port)?;
    if stopped(commands, Duration::ZERO) {
        return Ok(());
    }
    let _proxy = if cfg.mode == Mode::System {
        Some(host.proxy(root, cfg.port)?)
    } else {
        None
    };
    *state.lock().unwrap() = Snapshot {
        phase: Phase::Online,
        transport: Some(winner.kind),
        started: Some(Instant::now()),
        measuring: true,
        ..Default::default()
    };
    let (tx, rx) = mpsc::channel();
    let mut measuring = false;
    let mut request = true;
    let mut stats = Instant::now();
    loop {
        if request && !measuring {
            request = false;
            measuring = true;
            state.lock().unwrap().measuring = true;
            let tx = tx.clone();
            let config = cfg.clone();
            thread::spawn(move || {
                let elapsed = config.relay().and_then(|hop| ping(port, hop));
                let _ = tx.send(elapsed);
            });
        }
        if let Ok(result) = rx.try_recv() {
            measuring = false;
            let mut s = state.lock().unwrap();
            s.measuring = false;
            s.ping_ms = result.ok();
        }
        if Instant::now() >= stats {
            if router.child.try_wait()?.is_some() || winner.process.child.try_wait()?.is_some() {
                return Err(io::Error::other(
                    "The connection stopped unexpectedly. Please reconnect.",
                ));
            }
            let (read, written) = ctl.bytes()?;
            let mut s = state.lock().unwrap();
            s.read = read;
            s.written = written;
            stats = Instant::now() + 2 * SECOND;
        }
        let wait = if measuring {
            Duration::from_millis(160)
        } else {
            SECOND
        };
        match commands.recv_timeout(wait) {
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Command::Ping) if !measuring => request = true,
            _ => {}
        }
    }
    state.lock().unwrap().phase = Phase::Stopping;
    drop(_proxy);
    drop(router);
    let _ = ctl.query("SIGNAL SHUTDOWN");
    Ok(())
}

pub fn run(
    host: impl Host,
    engines: PathBuf,
    root: PathBuf,
    commands: Receiver<Command>,
    state: Status,
) {
    while let Ok(command) = commands.recv() {
        if let Command::Start(cfg) = command {
            *state.lock().unwrap() = Snapshot {
                phase: Phase::Connecting,
                ..Default::default()
            };
            let result = session(&host, &engines, &root, cfg, &commands, &state);
            *state.lock().unwrap() = match result {
                Ok(()) => Snapshot::default(),
                Err(e) => Snapshot {
                    phase: Phase::Error,
                    message: e.to_string(),
                    ..Default::default()
                },
            };
        }
    }
}

// Exercise the real transport executable, even when both the application
// and state paths contain spaces. Use a single loopback bridge with no
// connection to the public Tor network. No directory data is exchanged.
fn verify_bridge(host: &impl Host, engines: &Path, root: &Path) -> io::Result<()> {
    let sink = TcpListener::bind("127.0.0.1:0")?;
    sink.set_nonblocking(true)?;
    let bridges = fs::read_to_string(engines.join("bridges/obfs4.txt"))?;
    let cert = bridges
        .split_whitespace()
        .find(|s| s.starts_with("cert="))
        .ok_or_else(|| invalid("Missing obfs4 bridge certificate."))?;
    let cfg = Profile {
        transport: Transport::Custom,
        custom_bridge: format!("obfs4 {} {cert} iat-mode=0", sink.local_addr()?),
        ..Default::default()
    };
    let mut test = Attempt::start(host, &cfg, Transport::Custom, engines, root, false)?;
    let deadline = Instant::now() + 15 * SECOND;
    loop {
        test.poll()?;
        match sink.accept() {
            Ok((socket, _)) => {
                use std::io::Read;
                socket.set_nonblocking(false)?;
                socket.set_read_timeout(Some(3 * SECOND))?;
                (&socket).read_exact(&mut [0; 1])?;
                let control = test
                    .control
                    .as_mut()
                    .ok_or_else(|| invalid("Missing bridge control"))?;
                let port = control.socks()?;
                println!("Lyrebird reached loopback obfs4 bridge. Tor SOCKS port {port}.");
                return Ok(());
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
        if Instant::now() > deadline {
            return Err(invalid(format!(
                "Local obfs4 test timed out at {}%.",
                test.percent
            )));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Package smoke test. Never changes the machine proxy, creates an adapter or
/// makes an external connection. Exercise the exact binaries from the ZIP.
pub fn self_test(host: &impl Host, engines: &Path, root: &Path) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let mut cfg = Profile::default();
    for kind in [
        Transport::Direct,
        Transport::Snowflake,
        Transport::Obfs4,
        Transport::WebTunnel,
    ] {
        let dir = configure(&cfg, kind, engines, root)?;
        let check = Process::new(engine(engines, "tor/tor"))
            .current_dir(engines)
            .args(["--verify-config", "-f"])
            .arg(dir.join("torrc"))
            .status()?;
        if !check.success() {
            return Err(invalid(format!("Invalid {} profile.", kind.label())));
        }
    }
    let mut tor = Attempt::start(host, &cfg, Transport::Direct, engines, root, true)?;
    let deadline = Instant::now() + 20 * SECOND;
    loop {
        tor.poll()?;
        if tor.control.is_some() {
            break;
        }
        if Instant::now() > deadline {
            return Err(invalid("Tor control timeout."));
        }
        thread::sleep(Duration::from_millis(120));
    }
    let ctl = tor.control.as_mut().unwrap();
    println!(
        "Authenticated offline Tor control, traffic {:?}",
        ctl.bytes()?
    );
    ctl.query("SIGNAL SHUTDOWN")?;
    drop(tor);
    verify_bridge(host, engines, root)?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let dummy = listener.local_addr()?.port();
    cfg.port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    for mode in [Mode::Tunnel, Mode::System, Mode::Socks] {
        cfg.mode = mode;
        for chain in ["relay.example:1080", ""] {
            cfg.chain = chain.into();
            let routing = route::configuration(&cfg, dummy, engines)?;
            fs::write(root.join("route.json"), serde_json::to_vec(&routing)?)?;
            let status = Process::new(engine(engines, "sing-box"))
                .current_dir(root)
                .args(["check", "-c", "route.json"])
                .status()?;
            if !status.success() {
                return Err(invalid(format!("Invalid route for {mode:?}")));
            }
        }
    }
    for relay in ["", "relay.example:1080"] {
        cfg.chain = relay.into();
        let routing = route::configuration(&cfg, dummy, engines)?;
        fs::write(root.join("route.json"), serde_json::to_vec(&routing)?)?;
        let mut router = launch(
            host,
            &engine(engines, "sing-box"),
            root,
            &["run", "-c", "route.json"],
        )?;
        wait_for_proxy(&mut router, cfg.port)?;
        crate::loopback::verify(cfg.port, listener.try_clone()?, !relay.is_empty())?;
    }
    if cfg!(windows) && std::env::var("RUNNER_ENVIRONMENT").as_deref()==Ok("github-hosted") && std::env::var("DTX_TEST_WINDOWS_TUN").as_deref()==Ok("1"){
        // On hosted CI, route only reserved benchmark addresses into a real
        // Wintun adapter. No default route or system DNS settings are replaced.
        cfg.chain.clear();
        cfg.mode=Mode::Tunnel;
        let mut config=route::configuration(&cfg,dummy,engines)?;
        let tun=&mut config["inbounds"][1];
        tun["route_address"]=serde_json::json!(["198.18.0.0/15"]);
        tun["strict_route"]=false.into();
        tun["dns_mode"]="disabled".into();
        tun.as_object_mut().unwrap().remove("dns_address");
        config["log"]["level"]="info".into();
        fs::write(root.join("route.json"),serde_json::to_vec(&config)?)?;
        let mut router=launch(host,&engine(engines,"sing-box"),root,&["run","-c","route.json"])?;
        wait_for_proxy(&mut router,cfg.port)?;
        thread::sleep(2*SECOND);
        crate::loopback::tun(listener)?;
    }
    println!("All profiles and loopback listener verified.");
    Ok(())
}
