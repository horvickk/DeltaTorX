use super::*;
use crate::maintenance::{cache, due, fetch};
use deltatorx_core::gate::{parse, Server};
use std::{
    io,
    path::Path,
    sync::mpsc::{self, Receiver},
};

const SOURCE: &str =
    "https://raw.githubusercontent.com/the-Delta-Kronecker/Vpn-Gate/main/sstp_hosts.txt";
const FALLBACK: &str = "https://www.vpngate.net/api/iphone/";
const FILE: &str = "gate-directory.txt";

#[derive(Default)]
pub(super) struct Directory {
    entries: Vec<Server>,
    filter: String,
    info: String,
    checked: Option<Instant>,
    pending: Option<Receiver<io::Result<(Vec<Server>, bool)>>>,
}
fn unpack(body: &str) -> (Vec<Server>, bool) {
    let csv = body.lines().take(6).any(|l| l.starts_with("#HostName,"));
    (parse(body, csv), csv)
}
fn refresh(dir: &Path, port: Option<u16>) -> io::Result<(Vec<Server>, bool)> {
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
impl Directory {
    fn set(&mut self, entries: Vec<Server>, csv: bool) {
        self.info = format!(
            "{} servers  ·  {}",
            entries.len(),
            if csv {
                "VPN Gate candidates, SSTP availability varies"
            } else {
                "SSTP list"
            }
        );
        self.entries = entries;
    }
    fn reload(&mut self, ctx: &Context, dir: &Path, port: Option<u16>) {
        if self.pending.is_some() {
            return;
        }
        self.checked = Some(Instant::now());
        self.info = "Loading the VPN Gate directory…".into();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let path = dir.to_path_buf();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(refresh(&path, port));
            ctx.request_repaint();
        });
    }
    pub fn show(
        &mut self,
        ui: &mut Ui,
        draft: &mut Profile,
        root: &Path,
        network: bool,
        port: Option<u16>,
    ) {
        if self.checked.is_none() {
            if let Ok(data) = std::fs::read_to_string(root.join(FILE)) {
                let (entries, csv) = unpack(&data);
                self.set(entries, csv);
                if !self.entries.is_empty() && !due(&root.join(FILE)) {
                    self.checked = Some(Instant::now())
                }
            }
        }
        if network
            && self
                .checked
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(86400))
        {
            self.reload(ui.ctx(), root, port)
        }
        if let Some(result) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.pending = None;
            match result {
                Ok((entries, csv)) => self.set(entries, csv),
                Err(e) => self.info = e.to_string(),
            }
        }
        ui.horizontal(|ui| {
            section(ui, "Proxy chain");
            if ui
                .add_enabled(network && self.pending.is_none(), Button::new("Refresh"))
                .clicked()
            {
                self.reload(ui.ctx(), root, port)
            }
            if ui.button("Tor only").clicked() {
                draft.gate.clear();
                draft.chain.clear();
            }
            let label = if !draft.gate.is_empty() {
                format!("Tor  →  SSTP  ·  {}", draft.gate)
            } else if !draft.chain.is_empty() {
                "Tor  →  SOCKS5".into()
            } else {
                "Tor only".into()
            };
            ui.colored_label(MINT, label);
        });
        help(ui,"Save and reconnect to apply. Public VPN Gate operators can see outbound traffic. TLS verification is required.");
        ui.columns(2, |col| {
            caption(&mut col[0], "VPN GATE   /   SSTP");
            edit_line(
                &mut col[0],
                &mut self.filter,
                "Filter by country, code or server…",
            );
            caption(&mut col[1], "ALTERNATIVE SOCKS5 RELAY");
            if col[1]
                .add(
                    TextEdit::singleline(&mut draft.chain)
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 8))
                        .hint_text("host:port"),
                )
                .changed()
            {
                draft.gate.clear();
            }
        });
        help(ui, &self.info);
        let search = self.filter.trim().to_ascii_lowercase();
        let matches = self.entries.iter().filter(|v| {
            search.is_empty()
                || v.endpoint.contains(&search)
                || v.name.to_ascii_lowercase().contains(&search)
                || v.country.to_ascii_lowercase() == search
        });
        let mut shown = false;
        for v in matches {
            shown = true;
            let selected = draft.gate == v.endpoint;
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(selected, if selected { "Selected" } else { "Choose   " })
                    .clicked()
                {
                    draft.gate = v.endpoint.clone();
                    draft.chain.clear();
                }
                ui.colored_label(PURPLE, &v.country);
                ui.add_sized([185., 24.], Label::new(&v.name).truncate());
                ui.monospace(&v.endpoint);
            });
        }
        if !shown && !self.entries.is_empty() {
            help(ui, "No matching servers. Try a different country or name.")
        }
        if !network && self.entries.is_empty() {
            help(
                ui,
                "Open this tab while idle or connected to refresh the directory.",
            )
        }
        help(
            ui,
            "The list refreshes daily when opened. Requests use the current route when connected.",
        );
    }
}
