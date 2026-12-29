//! The unprivileged daemon passes a connected control socket to pkexec on
//! stdin/stdout. Nothing listens for connections while authentication runs.
use crate::{death_signal, sibling};
use deltatorx_core::{route_config, Mode, Profile};
use std::{
    fs,
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    os::{fd::OwnedFd, unix::fs::MetadataExt},
    path::Path,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
// One user session is serialized by the daemon. A pending desktop prompt
// must not prevent --off or Quit from cancelling the connection.
static CANCEL_AUTH: AtomicBool = AtomicBool::new(false);
pub(crate) fn cancel_auth(cancel: bool) {
    CANCEL_AUTH.store(cancel, Ordering::Release);
}

const SEC: Duration = Duration::from_secs(1);
const MAX: usize = 1024 * 1024;
const MARK: u32 = 0x44_54_58;

fn trusted(path: &Path) -> io::Result<()> {
    for part in path.ancestors() {
        let m = fs::symlink_metadata(part)?;
        if m.uid() != 0 || m.mode() & 0o022 != 0 || m.is_symlink() {
            return Err(io::Error::other(format!("Full tunnel needs a protected system installation (check {}). Run sudo ./install.sh --system from the package.",part.display())));
        }
    }
    Ok(())
}
pub fn check() -> io::Result<()> {
    trusted(&sibling("deltatorx-cli")?)?;
    trusted(&sibling("engines/sing-box")?)?;
    if !Path::new("/dev/net/tun").exists() {
        return Err(io::Error::other("Linux TUN is unavailable (/dev/net/tun)."));
    }
    if !Path::new("/usr/bin/pkexec").exists() {
        return Err(io::Error::other("Install polkit (pkexec) for Full tunnel."));
    }
    Ok(())
}
fn pair() -> io::Result<(TcpStream, TcpStream)> {
    let l = TcpListener::bind("127.0.0.1:0")?;
    let local = TcpStream::connect(l.local_addr()?)?;
    let (other, addr) = l.accept()?;
    if addr != local.local_addr()? {
        return Err(io::Error::other("Unexpected local peer."));
    }
    Ok((local, other))
}
pub fn request(cfg: &Profile, port: u16) -> io::Result<TcpStream> {
    check()?;
    let (mut client, child) = pair()?;
    client.set_read_timeout(Some(Duration::from_millis(200)))?;
    client.set_write_timeout(Some(5 * SEC))?;
    let mut process = Command::new("/usr/bin/pkexec")
        .arg("--disable-internal-agent")
        .arg(sibling("deltatorx-cli")?)
        .arg("--tunnel-worker")
        .stdin(Stdio::from(OwnedFd::from(child.try_clone()?)))
        .stdout(Stdio::from(OwnedFd::from(child)))
        .stderr(Stdio::null())
        .spawn()?;
    thread::spawn(move || {
        let _ = process.wait();
    });
    let mut signal = [0];
    let deadline = Instant::now() + 90 * SEC;
    loop {
        if CANCEL_AUTH.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Authorization cancelled.",
            ));
        }
        match client.read_exact(&mut signal) {
            Ok(()) => break,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) && Instant::now() < deadline =>
            {
                continue
            }
            Err(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Authorization cancelled or unavailable. Start a polkit agent and reconnect.",
                ))
            }
        }
    }
    if signal != [0] {
        return Err(io::Error::other("Invalid tunnel helper response."));
    }
    let bytes = serde_json::to_vec(&(port, cfg))?;
    if bytes.len() > MAX {
        return Err(io::Error::other("Settings too large."));
    }
    client.write_all(&(bytes.len() as u32).to_le_bytes())?;
    client.write_all(&bytes)?;
    client.set_read_timeout(Some(15 * SEC))?;
    client.read_exact(&mut signal)?;
    match signal[0] {
        1 => {
            client.set_nonblocking(true)?;
            Ok(client)
        }
        3 => Err(io::Error::other(
            "Kill Switch could not start. Check nftables.",
        )),
        _ => Err(io::Error::other(
            "Cannot start Full tunnel. Check TUN, ports and other VPNs.",
        )),
    }
}

fn nft(script: &str) -> io::Result<()> {
    let mut child = Command::new("nft")
        .args(["-f", "-"])
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?;
    let write = child.stdin.take().unwrap().write_all(script.as_bytes());
    let result = child.wait()?;
    write?;
    if !result.success() {
        return Err(io::Error::other("nftables transaction failed."));
    }
    Ok(())
}

struct Firewall;
impl Firewall {
    fn arm() -> io::Result<Self> {
        // A single atomic create refuses to overwrite an existing table.
        nft(&format!("create table inet deltatorx
add chain inet deltatorx output {{ type filter hook output priority 10; policy drop; }}
add rule inet deltatorx output oifname {{ \"lo\", \"DeltaTorX\" }} accept
add rule inet deltatorx output meta skuid 0 meta mark {MARK} accept
add rule inet deltatorx output udp sport 68 udp dport 67 accept
add rule inet deltatorx output udp sport 546 udp dport 547 accept
add rule inet deltatorx output icmpv6 type {{ nd-neighbor-solicit, nd-neighbor-advert, nd-router-solicit }} accept
"))?;
        Ok(Self)
    }
}
impl Drop for Firewall {
    fn drop(&mut self) {
        let _ = nft("delete table inet deltatorx\n");
    }
}

struct Router(Child);
impl Drop for Router {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_some() {
            return;
        }
        unsafe {
            libc::kill(self.0.id() as i32, libc::SIGTERM);
        }
        for _ in 0..50 {
            if self.0.try_wait().ok().flatten().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(40));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn plan(cfg: &Profile, port: u16, engines: &Path) -> io::Result<serde_json::Value> {
    if cfg.mode != Mode::Tunnel || port < 1024 || cfg.port == port {
        return Err(io::Error::other("Invalid tunnel request."));
    }
    let mut plan = route_config(cfg, port, engines)?;
    if cfg.kill_switch {
        plan["route"]["default_mark"] = MARK.into();
    }
    Ok(plan)
}

pub fn worker() -> io::Result<()> {
    if unsafe { libc::geteuid() } != 0 {
        return Err(io::Error::other("This helper needs polkit."));
    }
    let engines = sibling("engines")?;
    trusted(&engines.join("sing-box"))?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut signal = |byte| -> io::Result<()> {
        output.write_all(&[byte])?;
        output.flush()
    };
    signal(0)?;
    let mut len = [0; 4];
    input.read_exact(&mut len)?;
    let n = u32::from_le_bytes(len) as usize;
    if n > MAX {
        return Err(io::Error::other("Invalid tunnel request length."));
    }
    let mut buf = vec![0; n];
    input.read_exact(&mut buf)?;
    let (port, cfg): (u16, Profile) = serde_json::from_slice(&buf)?;
    let route = plan(&cfg, port, &engines)?;
    for item in route["route"]["rule_set"].as_array().into_iter().flatten() {
        trusted(Path::new(item["path"].as_str().unwrap()))?;
    }
    let stopped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        signal_hook::flag::register(sig, stopped.clone())?;
    }
    let _guard = if cfg.kill_switch {
        Some(Firewall::arm().inspect_err(|_| {
            let _ = signal(3);
        })?)
    } else {
        None
    };
    let mut cmd = Command::new(engines.join("sing-box"));
    cmd.current_dir(&engines)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .args(["run", "-c", "stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    if cfg.economy {
        cmd.env("GOMAXPROCS", "2").env("GOMEMLIMIT", "96MiB");
    }
    death_signal(&mut cmd);
    let mut child = Router(cmd.spawn()?);
    child
        .0
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(&route)?)?;
    let start = Instant::now();
    loop {
        if child.0.try_wait()?.is_some() || start.elapsed() > 10 * SEC {
            signal(4)?;
            return Err(io::Error::other("Routing engine unavailable."));
        }
        if unsafe { libc::if_nametoindex(c"DeltaTorX".as_ptr()) != 0 }
            && TcpStream::connect(("127.0.0.1", cfg.port)).is_ok()
        {
            break;
        }
        thread::sleep(Duration::from_millis(60));
    }
    let mut running = Some(child);
    signal(1)?;
    // EOF means the daemon exited. Keep the table through a router failure
    // while the daemon is alive, until the user explicitly disconnects.
    while !stopped.load(std::sync::atomic::Ordering::Relaxed) {
        let mut fd = libc::pollfd {
            fd: 0,
            events: libc::POLLIN,
            revents: 0,
        };
        match unsafe { libc::poll(&mut fd, 1, 500) } {
            -1 => break,
            0 => {}
            _ => {
                let mut byte = [0];
                if input.read_exact(&mut byte).is_err() || byte != [2] || !cfg.kill_switch {
                    break;
                }
                drop(running.take());
            }
        }
        if let Some(proc) = running.as_mut() {
            if proc.0.try_wait()?.is_some() {
                if !cfg.kill_switch {
                    break;
                }
                drop(running.take());
                signal(2)?;
            }
        }
    }
    Ok(())
}

#[test]
fn tunnel_rebuilds_config_and_marks_only_protected_sessions() {
    let mut p = Profile {
        mode: Mode::Tunnel,
        ..Default::default()
    };
    assert!(plan(&p, p.port, Path::new(".")).is_err());
    let route = plan(&p, 9191, Path::new(".")).unwrap();
    assert!(route["route"]["default_mark"].is_null());
    p.kill_switch = true;
    let route = plan(&p, 9191, Path::new(".")).unwrap();
    assert_eq!(route["route"]["default_mark"], MARK);
    p.routes = "bypass port:443".into();
    assert!(plan(&p, 9191, Path::new(".")).is_err());
}
