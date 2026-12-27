use crate::{tunnel, Mode, Profile};
use std::{io, net::IpAddr, process::Command};

#[derive(Clone, Debug)]
pub struct Probe {
    pub ms: u64,
    pub ip: Option<IpAddr>,
}

pub fn run(cfg: &Profile) -> io::Result<Probe> {
    let start = std::time::Instant::now();
    let mut cmd = system_curl()?;
    cmd.args([
        "-q",
        "--fail",
        "--silent",
        "--proto",
        "=https",
        "--connect-timeout",
        "9",
        "--max-time",
        "15",
        "--max-filesize",
        "8192",
    ]);
    if cfg.mode == Mode::Tunnel {
        let ip = tunnel::resolve("check.torproject.org")
            .map_err(|_| io::Error::other("Tunnel DNS failed. Check other VPN adapters."))?;
        // No proxy switch here: curl must really enter Wintun. Windows may
        // still have pre-tunnel DNS records cached, so pass the verified answer.
        cmd.args([
            "--noproxy",
            "*",
            "--resolve",
            &format!("check.torproject.org:443:{ip}"),
        ]);
    } else {
        cmd.args(["--proxy", &format!("socks5h://127.0.0.1:{}", cfg.port)]);
    }
    let result = cmd.arg("https://check.torproject.org/api/ip").output()?;
    if !result.status.success() {
        return Err(io::Error::other(
            "HTTPS check through the selected route failed. Try another transport or exit.",
        ));
    }
    parse(
        &result.stdout,
        cfg.relay()?.is_some() || !cfg.gate.is_empty(),
        start.elapsed().as_millis() as u64,
    )
}

fn parse(bytes: &[u8], relay: bool, ms: u64) -> io::Result<Probe> {
    let data: serde_json::Value = serde_json::from_slice(bytes)?;
    let ip = data["IP"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| io::Error::other("Invalid exit address."))?;
    if !relay && data["IsTor"] != true {
        return Err(io::Error::other(
            "This route did not use a recognized Tor exit.",
        ));
    }
    Ok(Probe { ms, ip: Some(ip) })
}

pub fn system_curl() -> io::Result<Command> {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot")
            .ok_or_else(|| io::Error::other("Missing Windows folder."))?;
        let mut curl = Command::new(std::path::PathBuf::from(root).join("System32/curl.exe"));
        curl.creation_flags(0x08000000);
        curl
    };
    #[cfg(not(windows))]
    let mut cmd = Command::new("curl");
    for key in [
        "no_proxy",
        "NO_PROXY",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        cmd.env_remove(key);
    }
    Ok(cmd)
}

#[test]
fn validates_exit_unless_a_second_hop_is_expected() {
    let body = br#"{"IP":"192.0.2.33","IsTor":false}"#;
    assert!(parse(body, false, 20).is_err());
    assert!(parse(body, true, 20).is_ok());
    assert!(parse(br#"{"IsTor":true}"#, false, 12).is_err());
    assert!(parse(br#"{"IP":"2001:db8::1","IsTor":true}"#, false, 12).is_ok());
}
