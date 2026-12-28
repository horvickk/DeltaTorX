//! Bounded downloads and shared offline caches for both desktop clients.
use crate::{
    bridges::usable,
    gate::{parse, Server},
    probe::system_curl,
    Transport,
};
use std::{fs, io, path::Path, time::Duration};
fn message(why: &str) -> io::Error {
    io::Error::other(why)
}

const COLLECTOR: &str =
    "https://raw.githubusercontent.com/center2055/OnionHop-Bridges-Collector/main/bridge/";
const DAY: Duration = Duration::from_secs(86400);

pub fn request(port: Option<u16>) -> io::Result<std::process::Command> {
    let mut cmd = system_curl()?;
    cmd.args([
        "-q",
        "--fail",
        "--silent",
        "--connect-timeout",
        "8",
        "--proto",
        "=https",
        "--user-agent",
        if cfg!(windows) {
            "DeltaTorX-Windows"
        } else {
            "DeltaTorX-Linux"
        },
    ]);
    if let Some(port) = port {
        cmd.args(["--proxy", &format!("socks5h://127.0.0.1:{port}")]);
    }
    Ok(cmd)
}
pub fn fetch(url: &str, port: Option<u16>) -> io::Result<Vec<u8>> {
    let out = request(port)?
        .args(["--max-filesize", "2097152", "--max-time", "18", url])
        .output()?;
    if !out.status.success() || out.stdout.len() > 2097152 {
        return Err(message("Download failed. Try again later."));
    }
    Ok(out.stdout)
}

pub fn cache(root: &Path, file: &str, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let path = root.join(file);
    let temp = path.with_extension(format!("part.{}", std::process::id()));
    fs::write(&temp, bytes)?;
    fs::rename(temp, path)
}
pub fn due(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_none_or(|age| age >= DAY)
}

pub fn bridges(root: &Path, port: Option<u16>) -> io::Result<String> {
    let mut files = std::collections::BTreeSet::new();
    for kind in [
        Transport::Combined,
        Transport::Fresh,
        Transport::Meek,
        Transport::Snowflake,
    ] {
        files.extend(kind.files().iter().copied());
    }
    let mut count = 0;
    let total = files.len();
    for name in files {
        let source = if name == "meek_lite" {
            "meek-azure"
        } else {
            name
        };
        if let Ok(data) = fetch(&format!("{COLLECTOR}{source}.txt"), port) {
            let kind = name
                .strip_suffix("_72h")
                .unwrap_or(name)
                .trim_end_matches("_ipv6");
            let lines = String::from_utf8_lossy(&data)
                .lines()
                .map(str::trim)
                .filter(|s| usable(s))
                .filter(|s| {
                    let head = s
                        .trim_start_matches("Bridge ")
                        .split_whitespace()
                        .next()
                        .unwrap_or("");
                    head == kind
                        || (kind == "vanilla" && head.parse::<std::net::SocketAddr>().is_ok())
                })
                .take(10000)
                .collect::<Vec<_>>()
                .join("\n");
            if !lines.is_empty() {
                cache(
                    &root.join("bridges"),
                    &format!("{name}.txt"),
                    lines.as_bytes(),
                )?;
                count += 1;
            }
        }
    }
    if count == 0 {
        return Err(message("Could not refresh bridges. Using saved lists."));
    }
    cache(root, "bridges.checked", b"ok")?;
    Ok(format!(
        "Updated {count} of {total} lists. Other lists are kept."
    ))
}

const SOURCE: &str =
    "https://raw.githubusercontent.com/the-Delta-Kronecker/Vpn-Gate/main/sstp_hosts.txt";
const FALLBACK: &str = "https://www.vpngate.net/api/iphone/";
pub const FILE: &str = "gate-directory.txt";
pub type Listing = io::Result<(Vec<Server>, bool)>;

pub fn unpack(body: &str) -> (Vec<Server>, bool) {
    let csv = body.lines().take(6).any(|l| l.starts_with("#HostName,"));
    (parse(body, csv), csv)
}
pub fn refresh(dir: &Path, port: Option<u16>) -> Listing {
    for (url, csv) in [(SOURCE, false), (FALLBACK, true)] {
        let Ok(body) = fetch(url, port) else { continue };
        let Ok(data) = std::str::from_utf8(&body) else {
            continue;
        };
        let list = parse(data, csv);
        if list.is_empty() {
            continue;
        }
        let _ = cache(dir, FILE, &body);
        return Ok((list, csv));
    }
    Err(io::Error::other(
        "Directory unavailable. Try again or keep the last saved list.",
    ))
}
