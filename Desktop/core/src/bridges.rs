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
    // Retain each input once and rotate lightweight slices. Only the chosen
    // lines are copied into the final Tor configuration.
    let mut lines = Vec::with_capacity(20);
    let memory;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos() as usize;
    if cfg.memory {
        memory = fs::read_to_string(root.join("working.txt")).unwrap_or_default();
        for line in memory.lines().take(64) {
            if bridge_line(line).is_ok_and(|(t, _)| files.iter().any(|f| f.starts_with(t)))
                && !lines.contains(&line)
            {
                lines.push(line);
                if lines.len() == 8 {
                    break;
                }
            }
        }
    }
    let inputs: Vec<_> = files
        .iter()
        .map(|name| {
            let path = format!("bridges/{name}.txt");
            fs::read_to_string(root.join(&path))
                .ok()
                .filter(|s| s.lines().any(usable))
                .or_else(|| fs::read_to_string(engines.join(&path)).ok())
                .unwrap_or_default()
        })
        .collect();
    let mut sets = Vec::new();
    for text in &inputs {
        let mut items = text
            .lines()
            .map(str::trim)
            .filter(|l| usable(l))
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
                    lines.push(*l);
                    if lines.len() == 20 {
                        return lines.join("\n");
                    }
                }
            }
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
    let connections = connections.to_ascii_uppercase();
    for line in torrc.lines().filter_map(|l| l.strip_prefix("Bridge ")) {
        if line.split_whitespace().any(|word| {
            word.len() == 40
                && word.bytes().all(|c| c.is_ascii_hexdigit())
                && connections.contains(&word.to_ascii_uppercase())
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

#[test]
fn mixed_lists_prioritize_matching_memory_and_bound_unique_entries() {
    let root = std::env::temp_dir().join(format!("DTX bridges-{}", std::process::id()));
    fs::create_dir_all(root.join("bridges")).unwrap();
    let memory = "192.0.2.1:42";
    fs::write(
        root.join("working.txt"),
        format!(
            "{}{}\n{memory}",
            "snowflake 192.0.2.2:43\n".repeat(12),
            memory
        ),
    )
    .unwrap();
    let list = (1..=90)
        .map(|p| format!("192.0.2.1:{p}"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(root.join("bridges/vanilla.txt"), list).unwrap();
    let picked = choose(&Profile::default(), Transport::Combined, &root, &root);
    assert_eq!(picked.lines().next(), Some(memory));
    assert_eq!(picked.lines().count(), 20);
    assert_eq!(
        picked
            .lines()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        20
    );
    fs::remove_dir_all(root).unwrap();
}
