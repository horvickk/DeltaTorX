use crate::{control::Control, invalid, profile::torrc, route, Mode, Profile, Transport};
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
/// state when a connection fails or when the user quits the app.
pub trait Host: Send + 'static {
    fn prepare(&self, command: &mut Process);
    fn supervise(&self, process: &Child) -> io::Result<Box<dyn Send>>;
    fn proxy(&self, state: &Path, port: u16) -> io::Result<Box<dyn Send>>;
    fn elevate(&self, _cfg: &Profile, _port: u16) -> io::Result<Option<TcpStream>> {
        Ok(None)
    }
    fn check_mode(&self, mode: Mode) -> io::Result<()>;
}

pub enum Command {
    Start(Profile),
    Ping,
    Inspect,
    Exit(String),
    Stop,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Phase {
    #[default]
    Idle,
    Connecting,
    Online,
    Blocked,
    Stopping,
    Error,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
    pub phase: Phase,
    pub message: String,
    pub candidates: Vec<(Transport, u8)>,
    pub transport: Option<Transport>,
    #[serde(skip)]
    pub started: Option<Instant>,
    pub ping_ms: Option<u64>,
    pub pinging: bool,
    pub https_ms: Option<u64>,
    pub measuring: bool,
    pub read: u64,
    pub written: u64,
    pub down_speed: u64,
    pub up_speed: u64,
    pub ip: Option<std::net::IpAddr>,
    pub country: Option<String>,
    pub log: Arc<Vec<String>>,
    pub circuits: Arc<Vec<crate::Circuit>>,
    pub hop: String,
    pub locked: bool,
    pub gate_pending: bool,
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
    #[cfg(test)]
    if exe.ends_with("gate.exe") && std::env::var("DTX_LIVE").as_deref() == Ok("1") {
        command.stderr(Stdio::inherit());
    }
    host.prepare(&mut command);
    let child = command.spawn().map_err(|e| {
        io::Error::other(format!(
            "Cannot start {} ({e}). Check the bundled engines.",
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
    resolver: Option<ProcessGuard>,
    dir: PathBuf,
    control: Option<Control>,
    percent: u8,
}

fn engine(engines: &Path, name: &str) -> PathBuf {
    engines.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

// DNSTT is a separate bundled transport, not a Lyrebird plugin. The
// non-elevated client uses a bundled DoH endpoint and a loopback bridge.
fn dns_bridge(
    host: &impl Host,
    engines: &Path,
    root: &Path,
    test_resolver: Option<&str>,
) -> io::Result<(ProcessGuard, String)> {
    let list = fs::read_to_string(engines.join("bridges/dnstt.txt"))?;
    let records = list
        .lines()
        .filter(|l| l.starts_with("dnstt ") && l.contains(" doh=https://"))
        .collect::<Vec<_>>();
    if records.is_empty() {
        return Err(invalid("No bundled DNSTT over HTTPS bridges."));
    }
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos() as usize;
    let parts = records[seed % records.len()]
        .split_whitespace()
        .collect::<Vec<_>>();
    let problem = || invalid("Invalid DNSTT bridge.");
    let fp = parts.get(2).ok_or_else(problem)?;
    let param = |prefix: &str| {
        parts
            .iter()
            .find_map(|s| s.strip_prefix(prefix))
            .ok_or_else(problem)
    };
    let key = param("pubkey=")?;
    let domain = param("domain=")?;
    let doh = param("doh=")?;
    if fp.len() != 40
        || key.len() != 64
        || !key.bytes().chain(fp.bytes()).all(|b| b.is_ascii_hexdigit())
        || domain.starts_with('-')
        || domain.is_empty()
        || !domain
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
        || !doh.starts_with("https://")
    {
        return Err(problem());
    }
    let endpoint = TcpListener::bind("127.0.0.1:0")?.local_addr()?;
    fs::write(root.join("bridge.pub"), key)?;
    let (flag, addr) = if let Some(local) = test_resolver {
        ("-udp", local)
    } else {
        ("-doh", doh)
    };
    let mut helper = launch(
        host,
        &engine(engines, "dnstt-client"),
        root,
        &[
            flag,
            addr,
            "-pubkey-file",
            "bridge.pub",
            domain,
            &endpoint.to_string(),
        ],
    )?;
    wait_for_proxy(&mut helper, endpoint.port())?;
    Ok((helper, format!("{endpoint} {fp}")))
}

fn configure(
    cfg: &Profile,
    kind: Transport,
    engines: &Path,
    root: &Path,
    local: Option<String>,
) -> io::Result<PathBuf> {
    let dir = root.join(format!("{kind:?}"));
    fs::create_dir_all(&dir)?;
    for item in ["control.port", "control.cookie"] {
        if let Err(e) = fs::remove_file(dir.join(item)) {
            if e.kind() != io::ErrorKind::NotFound {
                return Err(e);
            }
        }
    }
    let bridges = local.unwrap_or_else(|| crate::bridges::choose(cfg, kind, engines, root));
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
        let (resolver, local) = if kind == Transport::Dnstt {
            let (helper, line) = dns_bridge(host, engines, root, None)?;
            (Some(helper), Some(line))
        } else {
            (None, None)
        };
        let dir = configure(cfg, kind, engines, root, local)?;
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
            resolver,
            dir,
            control: None,
            percent: 0,
        })
    }

    fn poll(&mut self) -> io::Result<()> {
        if let Some(p) = &mut self.resolver {
            if p.child.try_wait()?.is_some() {
                return Err(io::Error::other("DNSTT stopped."));
            }
        }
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

enum Router {
    Local(ProcessGuard),
    Elevated(TcpStream),
}

impl Drop for Router {
    fn drop(&mut self) {
        if let Self::Elevated(pipe) = self {
            use std::io::Write;
            let _ = pipe.set_nonblocking(false);
            let _ = pipe.set_write_timeout(Some(SECOND));
            let _ = pipe.write_all(&[1]);
            // On Linux the helper closes this channel after tearing down the
            // interface and firewall. Wait before reporting Idle to --off.
            #[cfg(all(target_os = "linux", not(test)))]
            {
                use std::io::Read;
                let _ = pipe.set_read_timeout(Some(3 * SECOND));
                let _ = pipe.take(8).read_to_end(&mut Vec::new());
            }
        }
    }
}

impl Router {
    fn stopped(&mut self) -> io::Result<bool> {
        match self {
            Self::Local(p) => Ok(p.child.try_wait()?.is_some()),
            Self::Elevated(pipe) => match pipe.peek(&mut [0; 1]) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
                _ => Ok(true),
            },
        }
    }

    // A worker can report a failed router and keep its dynamic WFP filters
    // alive while waiting for the user's explicit disconnect.
    fn protected(&mut self) -> bool {
        use io::Read;
        let Self::Elevated(stream) = self else {
            return false;
        };
        loop {
            match stream.read(&mut [0; 1]) {
                Ok(1) => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return true,
                _ => return false,
            }
        }
    }

    fn start(
        host: &impl Host,
        engines: &Path,
        root: &Path,
        cfg: &Profile,
        port: u16,
    ) -> io::Result<Self> {
        let elevated = if cfg.mode == Mode::Tunnel {
            host.elevate(cfg, port)?
        } else {
            None
        };
        let mut handle = if let Some(stream) = elevated {
            Self::Elevated(stream)
        } else {
            let plan = route::configuration(cfg, port, engines)?;
            #[cfg(test)]
            let plan = if cfg.mode == Mode::Tunnel {
                let mut isolated = plan;
                crate::isolated_tun(&mut isolated);
                isolated
            } else {
                plan
            };
            fs::write(root.join("route.json"), serde_json::to_vec(&plan)?)?;
            Self::Local(launch(
                host,
                &engine(engines, "sing-box"),
                root,
                &["run", "-c", "route.json"],
            )?)
        };
        for _ in 0..100 {
            if handle.stopped()? {
                return Err(invalid(
                    "Routing engine stopped. Check the rules, local port and other VPN adapters.",
                ));
            }
            if TcpStream::connect_timeout(
                &([127, 0, 0, 1], cfg.port).into(),
                Duration::from_millis(50),
            )
            .is_ok()
            {
                return Ok(handle);
            }
            thread::sleep(Duration::from_millis(50));
        }
        Err(io::Error::other("The routing engine timed out."))
    }
}

fn note(state: &Status, cfg: &Profile, msg: impl Into<String>) {
    if !cfg.logging {
        return;
    }
    let mut s = state.lock().unwrap();
    let log = Arc::make_mut(&mut s.log);
    if log.len() >= 128 {
        log.remove(0);
    }
    let sec = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        % 86400;
    log.push(format!(
        "{:02}:{:02}:{:02}   {}",
        sec / 3600,
        sec / 60 % 60,
        sec % 60,
        msg.into()
    ));
}

// Lifetime is one user-initiated connection, including any Tor retry.
// A retry never calls elevate(), even if the worker has failed.
struct Tunnel {
    router: Router,
    port: u16,
    reserved: Option<TcpListener>,
}
fn prepare(
    host: &impl Host,
    engines: &Path,
    root: &Path,
    cfg: &Profile,
    state: &Status,
) -> io::Result<Option<Tunnel>> {
    cfg.validate()?;
    host.check_mode(cfg.mode)?;
    if cfg.mode != Mode::Tunnel {
        return Ok(None);
    }
    let public = claim(cfg.port)?;
    let reserved = claim(0)?;
    let port = reserved.local_addr()?.port();
    drop(public);
    note(state, cfg, "Starting full tunnel");
    let mut router = Router::start(host, engines, root, cfg, port)?;
    if cfg.kill_switch && !router.protected() {
        return Err(invalid("Kill Switch was not armed."));
    }
    if cfg.kill_switch {
        note(state, cfg, "Kill Switch active")
    }
    Ok(Some(Tunnel {
        router,
        port,
        reserved: Some(reserved),
    }))
}

fn claim(port: u16) -> io::Result<TcpListener> {
    TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .map_err(|_| invalid(format!("Port {port} is busy. Change it in Settings.")))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Check {
    Route,
    Retry,
    Manual,
}

impl Snapshot {
    fn https_failed(
        &mut self,
        check: Check,
        recovery: bool,
        error: io::Error,
    ) -> io::Result<Option<Check>> {
        // A manual diagnostic must never tear down a working connection.
        if check != Check::Manual && (self.phase != Phase::Online || recovery) {
            return if check == Check::Route {
                Ok(Some(Check::Retry))
            } else {
                Err(error)
            };
        }
        self.measuring = false;
        self.https_ms = None;
        self.ip = None;
        self.country = None;
        self.message = "HTTPS check failed. Test again or reconnect.".into();
        Ok(None)
    }
}

// Probe the actual Tor or SSTP socket. The public mixed listener can accept
// CONNECT before the destination is reached, or apply a bypass rule.
fn start_ping(backend: u16, cfg: &Profile, tx: mpsc::Sender<io::Result<u64>>) {
    let relay = cfg
        .relay()
        .map(|r| r.map(|(host, port)| (host.to_owned(), port)));
    thread::spawn(move || {
        let _ = tx.send(
            relay.and_then(|r| crate::ping(backend, r.as_ref().map(|(h, p)| (h.as_str(), *p)))),
        );
    });
}

fn session(
    host: &impl Host,
    engines: &Path,
    root: &Path,
    cfg: &Profile,
    commands: &Receiver<Command>,
    state: &Status,
    mut tunnel: Option<&mut Tunnel>,
) -> io::Result<()> {
    if stopped(commands, Duration::ZERO) {
        return Ok(());
    }
    let reservation = if tunnel.is_none() {
        Some(claim(cfg.port)?)
    } else {
        None
    };
    let pending_port = if let Some(t) = tunnel.as_deref_mut() {
        if t.router.stopped()? {
            return Err(invalid(
                "Tunnel helper unavailable. Disconnect and reconnect.",
            ));
        }
        Some(match t.reserved.take() {
            Some(l) => l,
            None => claim(t.port)?,
        })
    } else if !cfg.gate.is_empty() {
        Some(claim(0)?)
    } else {
        None
    };
    let preferred = fs::read(root.join("winner.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let mut queue = std::collections::VecDeque::from(cfg.candidates(preferred));
    let mut attempts: Vec<Attempt> = vec![];
    let mut failure = invalid("No available transports.");
    let deadline = Instant::now() + 180 * SECOND;
    let mut next = Instant::now();
    let mut winner = loop {
        if let Some(t) = &mut tunnel {
            if t.router.stopped()? {
                return Err(io::Error::other("Full tunnel closed during startup."));
            }
        }
        if cfg.economy && !queue.is_empty() && attempts.len() >= 2 && Instant::now() >= next {
            if let Some((idx, _)) = attempts.iter().enumerate().min_by_key(|(_, a)| a.percent) {
                attempts.remove(idx);
            }
        }
        while !queue.is_empty() && (!cfg.economy || attempts.is_empty() || Instant::now() >= next) {
            let kind = queue.pop_front().unwrap();
            note(state, cfg, format!("{}  ·  starting", kind.label()));
            match Attempt::start(host, cfg, kind, engines, root, false) {
                Ok(a) => {
                    attempts.push(a);
                    next = Instant::now()
                        + if attempts.len() > 1 {
                            25 * SECOND
                        } else {
                            7 * SECOND
                        };
                }
                Err(e) => {
                    note(state, cfg, e.to_string());
                    failure = e
                }
            }
        }
        if stopped(commands, Duration::from_millis(500)) {
            return Ok(());
        }
        attempts.retain_mut(|a| {
            let before = a.percent;
            match a.poll() {
                Ok(()) => {
                    if before / 10 != a.percent / 10 {
                        note(state, cfg, format!("{}  ·  {}%", a.kind.label(), a.percent))
                    }
                    true
                }
                Err(e) => {
                    note(state, cfg, e.to_string());
                    failure = e;
                    false
                }
            }
        });
        if attempts.is_empty() && queue.is_empty() {
            return Err(failure);
        }
        state.lock().unwrap().candidates = attempts.iter().map(|a| (a.kind, a.percent)).collect();
        if let Some(i) = attempts.iter().position(|a| a.percent == 100) {
            break attempts.swap_remove(i);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other(
                "No Tor circuit after 3 minutes. Try a different bridge.",
            ));
        }
    };
    drop(attempts);
    let ctl = winner.control.as_mut().unwrap();
    let mut gate = None;
    let backend = if let Some(listener) = pending_port {
        let port = listener.local_addr()?.port();
        drop(listener);
        if !cfg.gate.is_empty() {
            let (hostname, remote) = crate::gate::endpoint(&cfg.gate)?;
            let tor_port = ctl.socks()?;
            state.lock().unwrap().gate_pending = true;
            note(state, cfg, "Negotiating VPN Gate SSTP through Tor");
            let mut child = launch(
                host,
                &engine(engines, "gate"),
                root,
                &[
                    hostname,
                    &remote.to_string(),
                    &tor_port.to_string(),
                    &port.to_string(),
                ],
            )?;
            let deadline = Instant::now() + 45 * SECOND;
            loop {
                if stopped(commands, Duration::from_millis(160)) {
                    return Ok(());
                }
                if child.child.try_wait()?.is_some() || Instant::now() > deadline {
                    return Err(io::Error::other(
                        "VPN Gate SSTP failed. Choose another server in Settings.",
                    ));
                }
                if let Some(t) = tunnel.as_deref_mut() {
                    if t.router.stopped()? {
                        return Err(invalid("Full tunnel stopped."));
                    }
                }
                if TcpStream::connect_timeout(
                    &([127, 0, 0, 1], port).into(),
                    Duration::from_millis(100),
                )
                .is_ok()
                {
                    break;
                }
            }
            state.lock().unwrap().gate_pending = false;
            note(state, cfg, "VPN Gate SSTP ready");
            gate = Some(child);
        } else {
            ctl.query(&format!("SETCONF SocksPort=127.0.0.1:{port}"))?;
            if ctl.socks()? != port {
                return Err(io::Error::other("Tor did not accept the tunnel port."));
            }
        }
        port
    } else {
        ctl.socks()?
    };
    drop(reservation);
    let mut local;
    let router = match tunnel {
        Some(t) => &mut t.router,
        None => {
            local = Router::start(host, engines, root, cfg, backend)?;
            &mut local
        }
    };
    let mut inspector = crate::circuit::Inspector::default();
    if stopped(commands, Duration::ZERO) {
        return Ok(());
    }
    note(state, cfg, "Checking HTTPS and exit address");
    // Delay the system proxy switch and Online state until a real response.
    let mut proxy = None;
    let (tx, rx) = mpsc::channel();
    let (ping_tx, ping_rx) = mpsc::channel();
    let mut pinging = false;
    let mut measuring = false;
    let mut request = Some(Check::Route);
    let mut stats = Instant::now();
    let mut sample = Instant::now();
    let mut ready = false;
    loop {
        if let Some(check) = request.take_if(|_| !measuring && !pinging) {
            measuring = true;
            if ready {
                pinging = true;
                start_ping(backend, cfg, ping_tx.clone());
            }
            {
                let mut s = state.lock().unwrap();
                s.measuring = true;
                s.pinging = pinging;
            }
            let tx = tx.clone();
            let config = cfg.clone();
            thread::spawn(move || {
                let _ = tx.send((check, crate::probe::run(&config)));
            });
        }
        if let Ok((check, result)) = rx.try_recv() {
            measuring = false;
            match result {
                Ok(p) => {
                    if !ready {
                        if cfg.mode == Mode::System {
                            proxy = Some(host.proxy(root, cfg.port)?);
                        }
                        if cfg.memory {
                            if let Ok(orconns) = ctl.query("GETINFO orconn-status") {
                                crate::bridges::remember(root, &winner.dir, winner.kind, &orconns)
                            }
                        }
                        ready = true;
                        pinging = true;
                        start_ping(backend, cfg, ping_tx.clone());
                        let mut s = state.lock().unwrap();
                        s.pinging = true;
                        s.phase = Phase::Online;
                        s.started = Some(Instant::now());
                        s.transport = Some(winner.kind);
                        s.hop = if !cfg.gate.is_empty() {
                            format!("SSTP  {}", cfg.gate)
                        } else {
                            cfg.chain.clone()
                        };
                    }
                    let country = p.ip.and_then(|ip| {
                        let key = format!("ip-to-country/{ip}");
                        let response = ctl.query(&format!("GETINFO {key}")).ok()?;
                        let value = response.lines().next()?.split_once('=')?.1;
                        (value.len() == 2 && value.bytes().all(|c| c.is_ascii_alphabetic()))
                            .then(|| value.to_ascii_uppercase())
                    });
                    note(state, cfg, format!("HTTPS check passed in {} ms", p.ms));
                    let mut s = state.lock().unwrap();
                    s.measuring = false;
                    s.https_ms = Some(p.ms);
                    s.ip = p.ip;
                    s.country = country;
                    s.message.clear();
                }
                Err(e) => {
                    note(state, cfg, e.to_string());
                    let retry = state.lock().unwrap().https_failed(check, cfg.recovery, e)?;
                    if request.is_none() {
                        request = retry;
                    }
                }
            }
        }
        if let Ok(result) = ping_rx.try_recv() {
            pinging = false;
            match &result {
                Ok(ms) => note(state, cfg, format!("TCP ping  ·  {ms} ms")),
                Err(e) => note(state, cfg, format!("TCP ping failed: {e}")),
            }
            let mut s = state.lock().unwrap();
            s.pinging = false;
            s.ping_ms = result.ok();
        }
        if Instant::now() >= stats {
            let resolver_stopped = match &mut winner.resolver {
                Some(g) => g.child.try_wait()?.is_some(),
                None => false,
            };
            if let Some(p) = &mut gate {
                if p.child.try_wait()?.is_some() {
                    return Err(io::Error::other("VPN Gate SSTP session closed."));
                }
            }
            if resolver_stopped || router.stopped()? || winner.process.child.try_wait()?.is_some() {
                return Err(io::Error::other("The connection stopped unexpectedly."));
            }
            let (read, written) = ctl.bytes()?;
            let mut s = state.lock().unwrap();
            let elapsed = sample.elapsed().as_secs_f64().max(0.01);
            if s.read != 0 || s.written != 0 {
                s.down_speed = (read.saturating_sub(s.read) as f64 / elapsed) as u64;
                s.up_speed = (written.saturating_sub(s.written) as f64 / elapsed) as u64;
            }
            s.read = read;
            s.written = written;
            sample = Instant::now();
            stats = sample + if cfg.economy { 3 * SECOND } else { SECOND };
        }
        let wait = if measuring || pinging || request.is_some() {
            Duration::from_millis(200)
        } else {
            stats.saturating_duration_since(Instant::now())
        };
        match commands.recv_timeout(wait) {
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Command::Ping) if ready && !measuring && !pinging && request.is_none() => {
                request = Some(Check::Manual);
            }
            Ok(Command::Inspect) if ready => {
                let list = inspector.read(ctl, winner.kind);
                state.lock().unwrap().circuits = Arc::new(list);
            }
            Ok(Command::Exit(codes)) if ready => {
                let mut next = cfg.clone();
                next.exit = codes;
                let countries = next.countries()?;
                if countries.is_empty() {
                    ctl.query("RESETCONF ExitNodes")?;
                } else {
                    ctl.query(&format!("SETCONF ExitNodes={countries}"))?;
                }
                ctl.query("SIGNAL NEWNYM")?;
                note(state, cfg, "Exit preference changed for new circuits");
                request = Some(Check::Route);
            }
            _ => {}
        }
    }
    state.lock().unwrap().phase = Phase::Stopping;
    drop(proxy);
    drop(gate);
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
        if let Command::Start(mut cfg) = command {
            *state.lock().unwrap() = Snapshot {
                phase: Phase::Connecting,
                ..Default::default()
            };
            let mut tunnel = match prepare(&host, &engines, &root, &cfg, &state) {
                Ok(t) => t,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                    *state.lock().unwrap() = Snapshot::default();
                    continue;
                }
                Err(e) => {
                    note(&state, &cfg, e.to_string());
                    let mut s = state.lock().unwrap();
                    s.phase = Phase::Error;
                    s.message = e.to_string();
                    continue;
                }
            };
            let mut retried = false;
            loop {
                let log = state.lock().unwrap().log.clone();
                *state.lock().unwrap() = Snapshot {
                    phase: Phase::Connecting,
                    log,
                    locked: cfg.kill_switch && tunnel.is_some(),
                    ..Default::default()
                };
                let result = session(
                    &host,
                    &engines,
                    &root,
                    &cfg,
                    &commands,
                    &state,
                    tunnel.as_mut(),
                );
                if let Err(ref e) = result {
                    note(&state, &cfg, e.to_string());
                    if cfg.recovery
                        && tunnel
                            .as_mut()
                            .is_none_or(|t| !t.router.stopped().unwrap_or(true))
                        && !retried
                        && !matches!(
                            e.kind(),
                            io::ErrorKind::InvalidInput | io::ErrorKind::PermissionDenied
                        )
                    {
                        note(
                            &state,
                            &cfg,
                            "Recovery  ·  retrying with standard Tor settings",
                        );
                        retried = true;
                        cfg.template = crate::DEFAULT_TORRC.into();
                        cfg.memory = false;
                        if !stopped(&commands, 2 * SECOND) {
                            continue;
                        }
                        drop(tunnel);
                        *state.lock().unwrap() = Snapshot::default();
                        break;
                    }
                } else {
                    note(&state, &cfg, "Disconnected")
                }
                if let Err(ref err) = result {
                    if cfg.kill_switch {
                        if let Some(t) = tunnel.as_mut() {
                            // Keep the worker (and thus the filters) alive until Stop.
                            // If sing-box is still up, quiesce it for the blocked state.
                            let protected = t.router.protected();
                            if protected {
                                if let Router::Elevated(pipe) = &mut t.router {
                                    use std::io::Write;
                                    let _ = pipe.write_all(&[2]);
                                }
                                let log = state.lock().unwrap().log.clone();
                                *state.lock().unwrap() = Snapshot {
                                    phase: Phase::Blocked,
                                    locked: true,
                                    log,
                                    message: format!("{}  Disconnect to release Kill Switch.", err),
                                    ..Default::default()
                                };
                                while t.router.protected() {
                                    if stopped(&commands, SECOND) {
                                        break;
                                    }
                                }
                            }
                            if protected && t.router.protected() {
                                drop(tunnel);
                                *state.lock().unwrap() = Snapshot::default();
                                break;
                            }
                        }
                    }
                }
                drop(tunnel);
                let mut s = state.lock().unwrap();
                let (phase, message) = match result {
                    Ok(()) => (Phase::Idle, String::new()),
                    Err(e) => (Phase::Error, e.to_string()),
                };
                *s = Snapshot {
                    phase,
                    message,
                    log: s.log.clone(),
                    ..Default::default()
                };
                break;
            }
        }
    }
}

#[test]
fn failed_manual_https_preserves_tcp_ping_and_connection() {
    let mut s = Snapshot {
        phase: Phase::Online,
        ping_ms: Some(126),
        measuring: true,
        https_ms: Some(890),
        ip: Some([192, 0, 2, 1].into()),
        country: Some("DE".into()),
        ..Default::default()
    };
    let result = s.https_failed(Check::Manual, true, io::Error::other("timeout"));
    assert_eq!(result.unwrap(), None);
    assert_eq!(s.phase, Phase::Online);
    assert_eq!(s.ping_ms, Some(126));
    assert!(!s.measuring && s.https_ms.is_none());
    assert!(s.ip.is_none() && s.country.is_none());
    assert!(!s.message.is_empty());
}

#[test]
fn required_checks_still_retry_once_before_failure() {
    for (phase, recovery) in [(Phase::Connecting, false), (Phase::Online, true)] {
        let mut s = Snapshot {
            phase,
            ..Default::default()
        };
        let error = || io::Error::other("route failed");
        let retry = s.https_failed(Check::Route, recovery, error()).unwrap();
        assert_eq!(retry, Some(Check::Retry));
        assert!(s.https_failed(Check::Retry, recovery, error()).is_err());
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
                let previous = control.socks()?;
                let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
                control.query(&format!("SETCONF SocksPort=127.0.0.1:{port}"))?;
                if previous == port || control.socks()? != port {
                    return Err(invalid("Tor SOCKS port did not move."));
                }
                control.query("GETINFO orconn-status")?;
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

fn verify_tor(host: &impl Host, engines: &Path, dir: &Path) -> io::Result<bool> {
    let mut command = Process::new(engine(engines, "tor/tor"));
    command
        .current_dir(engines)
        .args(["--verify-config", "-f"])
        .arg(dir.join("torrc"));
    host.prepare(&mut command);
    Ok(command.status()?.success())
}

/// Offline package test. Only the explicit TUN test adds a temporary adapter.
pub fn self_test(host: &impl Host, engines: &Path, root: &Path) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let mut cfg = Profile::default();
    for kind in [
        Transport::Direct,
        Transport::Snowflake,
        Transport::Obfs4,
        Transport::WebTunnel,
        Transport::Vanilla,
        Transport::Meek,
        Transport::Combined,
        Transport::Fresh,
    ] {
        let dir = configure(&cfg, kind, engines, root, None)?;
        if !verify_tor(host, engines, &dir)? {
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
    let temp_port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    ctl.query(&format!("SETCONF SocksPort=127.0.0.1:{temp_port}"))?;
    ctl.query("SIGNAL SHUTDOWN")?;
    drop(tor);
    verify_bridge(host, engines, root)?;
    let sink = std::net::UdpSocket::bind("127.0.0.1:0")?;
    let (resolver, local) = dns_bridge(host, engines, root, Some(&sink.local_addr()?.to_string()))?;
    let profile = configure(&cfg, Transport::Dnstt, engines, root, Some(local))?;
    if !verify_tor(host, engines, &profile)? {
        return Err(invalid("Invalid DNSTT bridge."));
    }
    drop(resolver);
    drop(sink);
    println!("DNSTT loopback start and Tor configuration passed.");
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let dummy = listener.local_addr()?.port();
    cfg.port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    for mode in [Mode::Tunnel, Mode::System, Mode::Socks] {
        cfg.mode = mode;
        cfg.split = crate::Split::Only;
        cfg.processes = "example.exe".into();
        cfg.routes="block geosite:category-ads-all\nbypass geoip:ru\nbypass geosite:category-ru\nblock domain:ads.example\nbypass ip:192.0.2.0/24\nproxy protocol:tls".into();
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
    cfg.split = crate::Split::Off;
    cfg.routes.clear();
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
    if (cfg!(windows)
        && std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted")
        && std::env::var("DTX_TEST_WINDOWS_TUN").as_deref() == Ok("1"))
        || (cfg!(target_os = "linux") && std::env::var("DTX_TEST_LINUX_TUN").as_deref() == Ok("1"))
    {
        // On hosted CI, route only reserved benchmark addresses into a real
        // Wintun adapter. No default route or system DNS settings are replaced.
        cfg.chain.clear();
        cfg.mode = Mode::Tunnel;
        let mut config = route::configuration(&cfg, dummy, engines)?;
        crate::isolated_tun(&mut config);
        config["log"]["level"] = "info".into();
        fs::write(root.join("route.json"), serde_json::to_vec(&config)?)?;
        let mut router = launch(
            host,
            &engine(engines, "sing-box"),
            root,
            &["run", "-c", "route.json"],
        )?;
        wait_for_proxy(&mut router, cfg.port)?;
        thread::sleep(2 * SECOND);
        crate::loopback::tun(listener)?;
    }
    println!("All profiles and loopback listener verified.");
    Ok(())
}

/// Optional end-to-end check on a disposable Windows runner. The restricted
/// adapter routes only the synthetic benchmark subnet, never the default route.
#[cfg(all(test, windows))]
#[test]
#[ignore = "requires a hosted Windows runner and an explicit live test"]
fn public_route() {
    assert_eq!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref(),
        Ok("github-hosted")
    );
    assert_eq!(std::env::var("DTX_LIVE").as_deref(), Ok("1"));
    struct Runner;
    impl Host for Runner {
        fn prepare(&self, _: &mut Process) {}
        fn supervise(&self, _: &Child) -> io::Result<Box<dyn Send>> {
            Ok(Box::new(()))
        }
        fn check_mode(&self, mode: Mode) -> io::Result<()> {
            assert_eq!(mode, Mode::Tunnel);
            Ok(())
        }
        fn proxy(&self, _: &Path, _: u16) -> io::Result<Box<dyn Send>> {
            panic!("No system proxy in QA")
        }
    }
    let root = std::env::temp_dir().join(format!("DTX live {}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let dir = root.clone();
    let engines = PathBuf::from(std::env::var_os("DELTATORX_TEST_ENGINES").unwrap());
    let (tx, rx) = mpsc::channel();
    let status = Arc::new(Mutex::new(Snapshot::default()));
    let output = status.clone();
    let cfg = Profile {
        mode: Mode::Tunnel,
        transport: Transport::Direct,
        recovery: false,
        memory: false,
        port: TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port(),
        ..Default::default()
    };
    let mut cfg = cfg;
    if let Ok(server) = std::env::var("DTX_LIVE_GATE") {
        crate::gate::endpoint(&server).unwrap();
        cfg.gate = server;
    }
    let worker = thread::spawn(move || run(Runner, engines, dir, rx, output));
    tx.send(Command::Start(cfg.clone())).unwrap();
    let start = Instant::now();
    let mut last = None;
    let passed = loop {
        thread::sleep(SECOND);
        let s = status.lock().unwrap().clone();
        if last != s.candidates.first().copied() {
            last = s.candidates.first().copied();
            println!("Live Windows route: bootstrap {:?}", last);
        }
        if s.phase == Phase::Online {
            println!(
                "Live Windows route: verified HTTPS through the selected route in {:?} ms",
                s.https_ms
            );
            break true;
        }
        if s.phase == Phase::Error || start.elapsed() > 120 * SECOND {
            println!(
                "Live Windows route: unfinished at {:?}, {}",
                last, s.message
            );
            break false;
        }
    };
    let mut second = false;
    if passed {
        tx.send(Command::Inspect).unwrap();
        let addr = crate::tunnel::resolve("ip.me").unwrap();
        let reply = crate::probe::system_curl()
            .unwrap()
            .args([
                "-q",
                "--noproxy",
                "*",
                "--silent",
                "--max-time",
                "20",
                "--resolve",
                &format!("ip.me:443:{addr}"),
                "--output",
                "NUL",
                "--write-out",
                "%{http_code}",
                "https://ip.me/",
            ])
            .output()
            .unwrap();
        let code = String::from_utf8_lossy(&reply.stdout);
        println!("Live Windows route: ip.me returned HTTP {}", code);
        let repeat = crate::probe::run(&cfg);
        println!(
            "Live Windows route: repeated HTTPS probe {:?} ms",
            repeat.as_ref().map(|p| p.ms)
        );
        let s = status.lock().unwrap();
        let located = s
            .circuits
            .iter()
            .flat_map(|c| &c.hops)
            .filter(|h| h.country.is_some())
            .count();
        println!(
            "Local circuit view: {} circuits and {} geolocated hops",
            s.circuits.len(),
            located
        );
        second = located > 0
            && repeat.is_ok()
            && reply.status.success()
            && (code.starts_with('2') || code.starts_with('3'));
    }
    let _ = tx.send(Command::Stop);
    drop(tx);
    worker.join().unwrap();
    let _ = fs::remove_dir_all(root);
    assert!(passed && second);
}

#[test]
fn retry_keeps_one_worker_and_blocks_until_disconnect() {
    use std::{
        io::Read,
        sync::atomic::{AtomicUsize, Ordering},
    };
    struct Fake {
        elevations: Arc<AtomicUsize>,
        listener: TcpListener,
        held: Arc<Mutex<Option<(TcpStream, TcpListener)>>>,
    }
    impl Host for Fake {
        fn prepare(&self, _: &mut Process) {}
        fn supervise(&self, _: &Child) -> io::Result<Box<dyn Send>> {
            unreachable!()
        }
        fn proxy(&self, _: &Path, _: u16) -> io::Result<Box<dyn Send>> {
            unreachable!()
        }
        fn check_mode(&self, _: Mode) -> io::Result<()> {
            Ok(())
        }
        fn elevate(&self, cfg: &Profile, _: u16) -> io::Result<Option<TcpStream>> {
            self.elevations.fetch_add(1, Ordering::SeqCst);
            let pipe = TcpStream::connect(self.listener.local_addr()?)?;
            pipe.set_nonblocking(true)?;
            *self.held.lock().unwrap() = Some((self.listener.accept()?.0, claim(cfg.port)?));
            Ok(Some(pipe))
        }
    }
    let count = Arc::new(AtomicUsize::new(0));
    let router = claim(0).unwrap();
    let port = router.local_addr().unwrap().port();
    let peer = claim(0).unwrap();
    drop(router);
    let held = Arc::new(Mutex::new(None));
    let host = Fake {
        elevations: count.clone(),
        listener: peer,
        held: held.clone(),
    };
    let root = std::env::temp_dir().join(format!("DTX retry {} {port}", std::process::id()));
    let dir = root.clone();
    let state = Arc::new(Mutex::new(Snapshot::default()));
    let shared = state.clone();
    let (tx, rx) = mpsc::channel();
    let task = thread::spawn(move || run(host, dir.join("missing-binaries"), dir, rx, shared));
    let cfg = Profile {
        mode: Mode::Tunnel,
        kill_switch: true,
        port,
        transport: Transport::Direct,
        recovery: true,
        ..Default::default()
    };
    tx.send(Command::Start(cfg)).unwrap();
    for _ in 0..120 {
        if state.lock().unwrap().phase == Phase::Blocked {
            break;
        }
        thread::sleep(Duration::from_millis(50))
    }
    let status = state.lock().unwrap().clone();
    assert_eq!(status.phase, Phase::Blocked, "{}", status.message);
    assert!(status.locked);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_eq!(
        status.log.iter().filter(|l| l.contains("starting")).count(),
        2
    );
    tx.send(Command::Stop).unwrap();
    drop(tx);
    task.join().unwrap();
    assert_eq!(state.lock().unwrap().phase, Phase::Idle);
    let (mut socket, _listener) = held.lock().unwrap().take().unwrap();
    socket.set_read_timeout(Some(SECOND)).unwrap();
    let mut signals = [0u8; 2];
    socket.read_exact(&mut signals).unwrap();
    assert_eq!(signals, [2, 1]);
    let _ = fs::remove_dir_all(root);
}
