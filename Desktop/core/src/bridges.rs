use crate::{profile::bridge_line, Profile, Transport};
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub fn usable(raw: &str) -> bool {
    bridge_line(raw.trim()).is_ok()
}

pub fn choose(cfg: &Profile, kind: Transport, engines: &Path, root: &Path) -> String {
    let files = kind.files();
    if files.is_empty() {
        return String::new();
    }
    let mut lines = vec![];
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos() as usize;
    if cfg.memory {
        if let Ok(text) = fs::read_to_string(root.join("working.txt")) {
            for l in text.lines().filter(|s| usable(s)).take(8) {
                if files
                    .iter()
                    .any(|f| bridge_line(l).is_ok_and(|(t, _)| f.starts_with(t)))
                {
                    lines.push(l.to_owned())
                }
            }
        }
    }
    let mut sets = Vec::new();
    for name in files {
        let path = format!("bridges/{name}.txt");
        let text = fs::read_to_string(root.join(&path))
            .ok()
            .filter(|s| s.lines().any(usable))
            .or_else(|| fs::read_to_string(engines.join(&path)).ok())
            .unwrap_or_default();
        let mut items = text
            .lines()
            .map(str::trim)
            .filter(|l| usable(l))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if !items.is_empty() {
            let pivot = now % items.len();
            items.rotate_left(pivot);
            sets.push(items)
        }
    }
    for i in 0..20 {
        for set in &sets {
            if let Some(l) = set.get(i) {
                if !lines.contains(l) {
                    lines.push(l.clone())
                }
            }
        }
        if lines.len() >= 20 {
            break;
        }
    }
    lines.join("\n")
}

/// Only save a bridge whose identity appears on a live Tor OR connection.
pub fn remember(root: &Path, dir: &Path, kind: Transport, connections: &str) {
    if kind == Transport::Custom {
        return;
    }
    if let Ok(bytes) = serde_json::to_vec(&kind) {
        let _ = fs::write(root.join("winner.json"), bytes);
    }
    if kind.files().is_empty() {
        return;
    }
    let path = root.join("working.txt");
    let old = fs::read_to_string(&path).unwrap_or_default();
    let torrc = fs::read_to_string(dir.join("torrc")).unwrap_or_default();
    let mut saved = vec![];
    for line in torrc.lines().filter_map(|l| l.strip_prefix("Bridge ")) {
        if line.split_whitespace().any(|word| {
            word.len() == 40
                && word.bytes().all(|c| c.is_ascii_hexdigit())
                && connections
                    .to_ascii_uppercase()
                    .contains(&word.to_ascii_uppercase())
        }) {
            saved.push(line)
        }
    }
    if saved.is_empty() {
        return;
    }
    for line in old.lines().take(63) {
        if !saved.contains(&line) {
            saved.push(line)
        }
    }
    let _ = fs::write(path, saved.join("\n"));
}

#[test]
fn validates_downloads_and_ignores_directives() {
    assert!(usable("192.0.2.35:81 FINGERPRINT"));
    assert!(!usable("SocksPort 0.0.0.0:80"));
    assert!(!usable("obfs4 192.0.2.1:20\nDataDirectory /tmp"));
}
