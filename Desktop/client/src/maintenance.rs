//! Background maintenance uses a fixed GitHub repository. An update is
//! offered only if its exact installer name and SHA-256 digest are present.
use crate::VERSION;
use deltatorx_core::{bridges::usable, probe::system_curl, Profile, Transport};
use eframe::egui::Context;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

#[path = "installer.rs"]
mod installer;
pub use installer::{Stage, Transfer};

const LATEST: &str = "https://api.github.com/repos/horvickk/DeltaTorX/releases/latest";
const RELEASES: &str = "https://github.com/horvickk/DeltaTorX/releases/download/";
const COLLECTOR: &str =
    "https://raw.githubusercontent.com/center2055/OnionHop-Bridges-Collector/main/bridge/";
const DAY: Duration = Duration::from_secs(86400);

#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub tag: String,
    digest: String,
    size: u64,
}
fn version(tag: &str) -> Option<[u32; 3]> {
    let parts = tag
        .trim_start_matches('v')
        .split('.')
        .map(|p| p.parse::<u32>().ok())
        .collect::<Option<Vec<_>>>()?;
    parts.try_into().ok()
}
fn message(why: &str) -> io::Error {
    io::Error::other(why)
}
fn parse(bytes: &[u8], current: &str) -> io::Result<Option<Update>> {
    let release: serde_json::Value = serde_json::from_slice(bytes)?;
    let tag = release["tag_name"]
        .as_str()
        .ok_or_else(|| message("No release version."))?;
    if release["prerelease"] == true || release["draft"] == true {
        return Ok(None);
    }
    let Some(v) = version(tag) else {
        return Err(message("Invalid release version."));
    };
    if tag != format!("v{}.{}.{}", v[0], v[1], v[2]) {
        return Err(message("Unexpected version."));
    }
    if v <= version(current).ok_or_else(|| message("Unknown installed version."))? {
        return Ok(None);
    }
    let name = format!("deltatorx-{tag}-windows-x64-setup.exe");
    let asset = release["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|item| item["name"] == name))
        .ok_or_else(|| message("Windows installer not available yet."))?;
    let size = asset["size"]
        .as_u64()
        .filter(|n| (1..=installer::LIMIT).contains(n))
        .ok_or_else(|| message("Invalid Windows installer size."))?;
    let sha = asset["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| message("A verified Windows installer is not available yet."))?;
    Ok(Some(Update {
        tag: tag.into(),
        digest: sha.to_ascii_lowercase(),
        size,
    }))
}

fn request(port: Option<u16>) -> io::Result<std::process::Command> {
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
        "DeltaTorX-Windows",
    ]);
    if let Some(port) = port {
        cmd.args(["--proxy", &format!("socks5h://127.0.0.1:{port}")]);
    }
    Ok(cmd)
}
pub(crate) fn fetch(url: &str, port: Option<u16>) -> io::Result<Vec<u8>> {
    let out = request(port)?
        .args(["--max-filesize", "2097152", "--max-time", "18", url])
        .output()?;
    if !out.status.success() || out.stdout.len() > 2097152 {
        return Err(message("Download failed. Try again later."));
    }
    Ok(out.stdout)
}

pub(crate) fn cache(root: &Path, file: &str, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let path = root.join(file);
    let temp = path.with_extension("part");
    fs::write(&temp, bytes)?;
    fs::rename(temp, path)
}
pub(crate) fn due(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_none_or(|age| age >= DAY)
}

fn bridges(root: &Path, port: Option<u16>) -> io::Result<String> {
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

enum Event {
    Release(io::Result<Option<Update>>),
    Bridges(io::Result<String>),
}
pub struct Maintenance {
    root: PathBuf,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    pub update: Option<Update>,
    pub info: String,
    pub lists: String,
    pub installer: Option<PathBuf>,
    pub checking: bool,
    pub refreshing: bool,
    pub transfer: Option<Transfer>,
    next: Instant,
    next_lists: Instant,
}
impl Maintenance {
    pub fn new(root: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let update = fs::read(root.join("latest.json"))
            .ok()
            .and_then(|d| parse(&d, VERSION).ok().flatten());
        Self {
            root,
            tx,
            rx,
            update,
            info: String::new(),
            lists: String::new(),
            installer: None,
            checking: false,
            refreshing: false,
            transfer: None,
            next: Instant::now(),
            next_lists: Instant::now(),
        }
    }
    fn spawn(&self, ctx: &Context, f: impl FnOnce(&Path) -> Event + Send + 'static) {
        let (tx, root, ctx) = (self.tx.clone(), self.root.clone(), ctx.clone());
        thread::spawn(move || {
            let _ = tx.send(f(&root));
            ctx.request_repaint();
        });
    }
    pub fn check(&mut self, ctx: &Context, port: Option<u16>) {
        if self.checking || self.transfer.is_some() {
            return;
        }
        self.checking = true;
        self.next = Instant::now() + Duration::from_secs(3600);
        self.info = "Checking GitHub…".into();
        self.spawn(ctx, move |root| {
            Event::Release((|| {
                let data = fetch(LATEST, port)?;
                let update = parse(&data, VERSION)?;
                cache(root, "latest.json", &data)?;
                Ok(update)
            })())
        });
    }
    pub fn refresh(&mut self, ctx: &Context, port: Option<u16>) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        self.next_lists = Instant::now() + Duration::from_secs(3600);
        self.lists = "Refreshing bridge lists…".into();
        self.spawn(ctx, move |root| Event::Bridges(bridges(root, port)));
    }
    pub fn download(&mut self, ctx: &Context, port: Option<u16>) {
        if self.checking || self.transfer.is_some() {
            return;
        }
        if let Some(update) = self.update.clone() {
            self.installer = None;
            self.info.clear();
            match Transfer::start(update, self.root.clone(), port) {
                Ok(job) => self.transfer = Some(job),
                Err(e) => self.info = e.to_string(),
            }
            ctx.request_repaint();
        }
    }
    pub fn poll(&mut self, ctx: &Context, cfg: &Profile, online: bool, idle: bool, port: u16) {
        if let Some(job) = &mut self.transfer {
            if let Some(result) = job.poll() {
                self.transfer = None;
                self.info = match result {
                    Ok(path) => {
                        self.installer = Some(path);
                        "SHA-256 verified. Your saved settings are kept during updates.".into()
                    }
                    Err(e) => e.to_string(),
                };
            } else {
                ctx.request_repaint_after(Duration::from_millis(150));
            }
        }
        while let Ok(evt) = self.rx.try_recv() {
            match evt {
                Event::Release(r) => {
                    self.checking = false;
                    self.info = match r {
                        Err(e) => e.to_string(),
                        Ok(x) => {
                            if self.update != x {
                                self.installer = None;
                            }
                            self.update = x;
                            if let Some(v) = &self.update {
                                format!("{} available", v.tag)
                            } else {
                                "You have the latest version.".into()
                            }
                        }
                    }
                }
                Event::Bridges(r) => {
                    self.refreshing = false;
                    self.lists = r.unwrap_or_else(|e| e.to_string())
                }
            }
        }
        if cfg.updates && (idle || online) && Instant::now() >= self.next {
            self.next = Instant::now() + Duration::from_secs(3600);
            if due(&self.root.join("latest.json")) {
                self.check(ctx, online.then_some(port))
            }
        }
        if cfg.bridge_updates && online && Instant::now() >= self.next_lists {
            self.next_lists = Instant::now() + Duration::from_secs(3600);
            if due(&self.root.join("bridges.checked")) {
                self.refresh(ctx, Some(port))
            }
        }
        if cfg.updates {
            ctx.request_repaint_after(Duration::from_secs(3600));
        }
    }
}

#[test]
fn check_release_architecture_digest_and_order() {
    let mut data = serde_json::json!({"tag_name":"v1.10.1","assets":[{"name":"app.apk"},{"name":"deltatorx-v1.10.1-windows-x64-setup.exe","size":1024,"digest":format!("sha256:{}","d".repeat(64))}]});
    let raw = serde_json::to_vec(&data).unwrap();
    assert!(parse(&raw, "1.9.9").unwrap().is_some());
    assert!(parse(&raw, "1.10.1").unwrap().is_none());
    for invalid in [0, installer::LIMIT + 1] {
        data["assets"][1]["size"] = invalid.into();
        assert!(parse(&serde_json::to_vec(&data).unwrap(), "1.9.9").is_err());
    }
    data["assets"][1]["size"] = 1024.into();
    data["assets"][1]["digest"] = "bad".into();
    assert!(parse(&serde_json::to_vec(&data).unwrap(), "1.9.9").is_err());
    data["draft"] = true.into();
    assert!(parse(&serde_json::to_vec(&data).unwrap(), "1.9.9")
        .unwrap()
        .is_none());
}
