//! Only the router needs elevation. The UI and Tor stay in their original session.
//! Closing the authenticated control stream stops the helper and its Job Object.
use deltatorx_core::{route_config, Mode, Profile};
use std::{
    env,
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptGenRandom(algorithm: *mut std::ffi::c_void, out: *mut u8, len: u32, flags: u32)
        -> i32;
}

fn timeout(stream: &TcpStream) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))
}

pub fn request(cfg: &Profile, tor_port: u16) -> io::Result<TcpStream> {
    launch(cfg, tor_port, false)
}
fn launch(cfg: &Profile, tor_port: u16, isolated: bool) -> io::Result<TcpStream> {
    let server = TcpListener::bind("127.0.0.1:0")?;
    server.set_nonblocking(true)?;
    let mut random = [0u8; 16];
    if unsafe { BCryptGenRandom(std::ptr::null_mut(), random.as_mut_ptr(), 16, 2) } != 0 {
        return Err(io::Error::other("Cannot initialize the tunnel session."));
    }
    let token = u128::from_le_bytes(random);
    let exe: Vec<_> = env::current_exe()?
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let verb: Vec<_> = "runas\0".encode_utf16().collect();
    let flag = if isolated {
        "--test-tunnel-worker"
    } else {
        "--tunnel-worker"
    };
    let args: Vec<_> = format!("{flag} {} {token}\0", server.local_addr()?.port())
        .encode_utf16()
        .collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            exe.as_ptr(),
            args.as_ptr(),
            std::ptr::null(),
            0,
        )
    };
    if result as isize <= 32 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied,"Administrator access was cancelled or unavailable. Select System proxy or allow the Windows prompt."));
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        let (mut stream, _) = match server.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(60));
                continue;
            }
            Err(e) => return Err(e),
        };
        timeout(&stream)?;
        let mut proof = [0; 16];
        if stream.read_exact(&mut proof).is_err() || proof != random {
            continue;
        }
        let bytes = serde_json::to_vec(&(tor_port, cfg))?;
        stream.write_all(&(bytes.len() as u32).to_le_bytes())?;
        stream.write_all(&bytes)?;
        stream.set_read_timeout(Some(Duration::from_secs(22)))?;
        let mut ready = [0; 1];
        stream.read_exact(&mut ready).map_err(|_| {
            io::Error::other("The tunnel helper could not start the routing engine.")
        })?;
        if ready[0] == 3 {
            return Err(io::Error::other(
                "Could not activate Kill Switch. Check Windows Filtering Platform and other VPNs.",
            ));
        }
        if ready[0] != 1 {
            return Err(io::Error::other(
                "Check the Wintun adapter and tunnel permissions.",
            ));
        }
        stream.set_nonblocking(true)?;
        return Ok(stream);
    }
    Err(io::Error::other(
        "Timed out waiting for the Windows tunnel helper.",
    ))
}

pub fn serve(engines: &Path, port: u16, token: u128, isolated: bool) -> io::Result<()> {
    if !super::platform::is_admin() {
        return Err(io::Error::other("Administrator access is required."));
    }
    let mut control =
        TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(3))?;
    timeout(&control)?;
    control.write_all(&token.to_le_bytes())?;
    let mut size = [0; 4];
    control.read_exact(&mut size)?;
    let n = u32::from_le_bytes(size) as usize;
    if n > 262144 {
        return Err(io::Error::other("Settings are too large."));
    }
    let mut buf = vec![0; n];
    control.read_exact(&mut buf)?;
    let (tor_port, profile): (u16, Profile) = serde_json::from_slice(&buf)?;
    if profile.mode != Mode::Tunnel || tor_port < 1024 || tor_port == profile.port {
        return Err(io::Error::other("Invalid tunnel request."));
    }
    // Construct the route here. Never accept executable paths, arbitrary router
    // configuration, environment variables or shell commands over the channel.
    let mut route = route_config(&profile, tor_port, engines)?;
    if isolated {
        deltatorx_core::isolated_tun(&mut route);
    }
    let router = engines.join("sing-box.exe");
    let protection = if profile.kill_switch && !isolated {
        match crate::firewall::Guard::arm(&router) {
            Ok(guard) => Some(guard),
            Err(err) => {
                let _ = control.write_all(&[3]);
                return Err(err);
            }
        }
    } else {
        None
    };
    let mut cmd = Command::new(&router);
    if profile.economy {
        cmd.env("GOMAXPROCS", "2").env("GOMEMLIMIT", "96MiB");
    }
    let mut proc = cmd
        .current_dir(engines)
        .args(["run", "-c", "stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .spawn()?;
    let group = match super::platform::job(&proc) {
        Ok(g) => g,
        Err(e) => {
            let _ = proc.kill();
            let _ = proc.wait();
            return Err(e);
        }
    };
    serde_json::to_writer(proc.stdin.take().unwrap(), &route)?;
    if let Some(guard) = &protection {
        let start = Instant::now();
        loop {
            if proc.try_wait()?.is_some() || start.elapsed() > Duration::from_secs(12) {
                let _ = control.write_all(&[3]);
                return Err(io::Error::other("Wintun was not ready for Kill Switch."));
            }
            if TcpStream::connect_timeout(
                &([127, 0, 0, 1], profile.port).into(),
                Duration::from_millis(100),
            )
            .is_ok()
                && guard.permit_adapter().is_ok()
            {
                break;
            }
            thread::sleep(Duration::from_millis(100))
        }
    }
    control.write_all(&[1])?;
    control.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut running = Some(group);
    let mut clean = false;
    loop {
        let mut cmd = [0; 1];
        match control.read(&mut cmd) {
            Ok(1) if cmd[0] == 1 => {
                clean = true;
                break;
            }
            Ok(1) if cmd[0] == 2 && protection.is_some() => {
                drop(running.take());
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            _ => break,
        }
        if running.is_some() && proc.try_wait()?.is_some() {
            if protection.is_none() {
                break;
            }
            drop(running.take());
            if control.write_all(&[2]).is_err() {
                break;
            }
        }
    }
    drop(running);
    let _ = proc.wait();
    if protection.is_some() && !clean {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, MB_ICONWARNING, MB_SETFOREGROUND,
        };
        let msg="DeltaTorX closed unexpectedly. Kill Switch is blocking traffic. Press OK to restore your normal connection.\0".encode_utf16().collect::<Vec<_>>();
        let title = "DeltaTorX Kill Switch\0".encode_utf16().collect::<Vec<_>>();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                msg.as_ptr(),
                title.as_ptr(),
                MB_ICONWARNING | MB_SETFOREGROUND,
            );
        }
    }
    drop(protection);
    Ok(())
}

pub fn verify() -> io::Result<()> {
    if !super::platform::is_admin()
        || env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
    {
        return Err(io::Error::other(
            "Helper check requires an isolated, elevated Windows runner.",
        ));
    }
    let peer = TcpListener::bind("127.0.0.1:0")?;
    let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let cfg = Profile {
        mode: Mode::Tunnel,
        port,
        ..Default::default()
    };
    let pipe = launch(&cfg, peer.local_addr()?.port(), true)?;
    let now = Instant::now();
    loop {
        if TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(100))
            .is_ok()
        {
            break;
        }
        if now.elapsed() > Duration::from_secs(8) {
            return Err(io::Error::other("Tunnel helper did not start."));
        }
        thread::sleep(Duration::from_millis(80));
    }
    thread::sleep(Duration::from_secs(2));
    deltatorx_core::check_adapter(peer)?;
    crate::firewall::verify(&crate::engines()?.join("sing-box.exe"))?;
    drop(pipe);
    for _ in 0..50 {
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100))
    }
    Err(io::Error::other("Tunnel helper did not release its port."))
}
