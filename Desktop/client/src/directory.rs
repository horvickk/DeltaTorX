use super::*;
use crate::maintenance::{cache, due, fetch};
use deltatorx_core::gate::{latency, parse, Server};
use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::mpsc::{self, Receiver},
};

const SOURCE: &str =
    "https://raw.githubusercontent.com/the-Delta-Kronecker/Vpn-Gate/main/sstp_hosts.txt";
const FALLBACK: &str = "https://www.vpngate.net/api/iphone/";
const FILE: &str = "gate-directory.txt";
type Listing = io::Result<(Vec<Server>, bool)>;

// Keep at most eight requests in flight, even for the full 500-row directory.
// Each batch has its own channel so late results cannot enter the next run.
struct Pings {
    queue: Arc<Mutex<Vec<Server>>>,
    results: Receiver<(String, Option<u64>)>,
}

impl Pings {
    fn start(entries: &[Server], port: Option<u16>) -> Self {
        let queue = Arc::new(Mutex::new(
            entries.iter().rev().cloned().collect::<Vec<_>>(),
        ));
        let (sender, results) = mpsc::channel();
        for _ in 0..entries.len().min(8) {
            let queue = queue.clone();
            let tx = sender.clone();
            std::thread::spawn(move || loop {
                let next = queue.lock().unwrap().pop();
                let Some(server) = next else { break };
                let ms = latency(&server, port).ok();
                if tx.send((server.endpoint, ms)).is_err() {
                    break;
                }
            });
        }
        Self { queue, results }
    }
}

impl Drop for Pings {
    fn drop(&mut self) {
        self.queue.lock().unwrap().clear();
    }
}

#[derive(Default)]
pub(super) struct Directory {
    entries: Vec<Server>,
    cached: bool,
    pings: Option<Pings>,
    times: HashMap<String, Option<u64>>,
    measured_port: Option<u16>,
    filter: String,
    info: String,
    checked: Option<Instant>,
    pending: Option<Receiver<Listing>>,
}
fn unpack(body: &str) -> (Vec<Server>, bool) {
    let csv = body.lines().take(6).any(|l| l.starts_with("#HostName,"));
    (parse(body, csv), csv)
}
fn refresh(dir: &Path, port: Option<u16>) -> Listing {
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
    pub fn preview(&mut self, draft: &mut Profile) {
        self.cached = true;
        let sample = "=== Japan (JP) ===
sample-1.opengw.net:443
=== Korea (KR) ===
sample-2.opengw.net:5555
=== Germany (DE) ===
sample-3.opengw.net:443";
        self.set(parse(sample, false), false);
        draft.gate.clone_from(&self.entries[0].endpoint);
    }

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
        self.pings = None;
        self.times.clear();
        self.entries = entries;
    }
    fn reload(&mut self, ctx: &Context, dir: &Path, port: Option<u16>) {
        if self.pending.is_some() || self.pings.is_some() {
            return;
        }
        self.checked = Some(Instant::now());
        self.times.clear();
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
    pub fn stop(&mut self) {
        self.pings = None;
    }

    fn poll_pings(&mut self, ctx: &Context, network: bool, port: Option<u16>) {
        if !network || self.measured_port != port {
            self.stop();
            self.times.clear();
            return;
        }
        let Some(batch) = &self.pings else { return };
        loop {
            match batch.results.try_recv() {
                Ok((host, ms)) => {
                    self.times.insert(host, ms);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        self.pings = None;
        // Keep rows stationary while the checks are in progress.
        self.entries.sort_by_key(|v| {
            self.times
                .get(&v.endpoint)
                .copied()
                .flatten()
                .unwrap_or(u64::MAX)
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
        if !self.cached {
            self.cached = true;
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
        self.poll_pings(ui.ctx(), network, port);
        ui.spacing_mut().item_spacing = vec2(10., 7.);
        ui.horizontal(|ui| {
            section(ui, "Proxy chain");
            let ready = network && self.pending.is_none();
            if ui.add_enabled(ready && self.pings.is_none(), Button::new("Refresh")).clicked() {
                self.reload(ui.ctx(), root, port)
            }
            if self.pings.is_some() {
                if ui.button("Stop ping").clicked() {
                    self.stop();
                }
            } else if ui.add_enabled(ready && !self.entries.is_empty(), Button::new("Ping all"))
                .on_hover_text("Measure TCP time to every listed server, including filtered rows. This does not test SSTP login.")
                .clicked() {
                self.times.clear();
                self.measured_port = port;
                self.pings = Some(Pings::start(&self.entries, port));
                ui.ctx().request_repaint();
            }
            if ui.button("Tor only").clicked() {
                draft.gate.clear();
                draft.chain.clear();
            }
            let label = if !draft.gate.is_empty() {
                format!("Tor + SSTP  ·  {}", draft.gate)
            } else if !draft.chain.is_empty() {
                "Tor + SOCKS5".into()
            } else {
                "Tor only".into()
            };
            ui.add(Label::new(RichText::new(&label).color(MINT)).truncate()).on_hover_text(label);
        });
        help(ui,"Save and reconnect to apply. Public VPN Gate operators can see outbound traffic. TLS is required.");
        let mut reset_scroll = false;
        ui.columns(2, |col| {
            caption(&mut col[0], "VPN GATE   /   SSTP");
            reset_scroll = edit_line(
                &mut col[0],
                &mut self.filter,
                "Filter by country, code or server…",
            )
            .changed();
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
        ui.horizontal(|ui| {
            let route = if !network {
                "Ping unavailable"
            } else if port.is_some() {
                "TCP via local proxy"
            } else {
                "TCP direct · servers see your IP"
            };
            let status = if self.pings.is_some() || !self.times.is_empty() {
                let ok = self.times.values().flatten().count();
                format!(
                    "{} / {} checked   ·   {ok} reachable",
                    self.times.len(),
                    self.entries.len()
                )
            } else {
                self.info.clone()
            };
            ui.add(
                Label::new(
                    RichText::new(route)
                        .color(if port.is_some() { MINT } else { GOLD })
                        .size(14.),
                )
                .truncate(),
            );
            ui.separator();
            ui.add(Label::new(RichText::new(&status).size(14.).color(MUTED)).truncate())
                .on_hover_text(status);
        });
        let search = self.filter.trim().to_ascii_lowercase();
        let matches: Vec<_> = self
            .entries
            .iter()
            .filter(|v| {
                search.is_empty()
                    || v.endpoint.contains(&search)
                    || v.name.to_ascii_lowercase().contains(&search)
                    || v.country.eq_ignore_ascii_case(&search)
            })
            .collect();
        if matches.is_empty() {
            if !self.entries.is_empty() {
                help(ui, "No matching servers. Try a different country or name.")
            } else if !network {
                help(
                    ui,
                    "Open this tab while idle or connected to refresh the directory.",
                )
            }
            return;
        }
        const HEIGHT: f32 = 32.;
        ui.spacing_mut().item_spacing.y = 4.;
        let mut list = ScrollArea::vertical()
            .id_salt("vpn-gate")
            .auto_shrink([false, false]);
        if reset_scroll {
            list = list.vertical_scroll_offset(0.);
        }
        list.show_rows(ui, HEIGHT, matches.len(), |ui, rows| {
            for i in rows {
                let v = matches[i];
                let selected = draft.gate == v.endpoint;
                let (ping, color) = match self.times.get(&v.endpoint) {
                    Some(Some(ms)) => (format!("{ms} ms"), MINT),
                    Some(None) => ("Failed".into(), RED),
                    None if self.pings.is_some() => ("…".into(), MUTED),
                    None => ("—".into(), MUTED),
                };
                ui.push_id(&v.endpoint, |ui| {
                    ui.horizontal(|ui| {
                        // Keep the entire button (including its hover outline) inside the clip.
                        ui.add_space(6.);
                        let title = if selected { "Deselect" } else { "Choose" };
                        if ui
                            .add_sized([96., HEIGHT], Button::new(title).selected(selected))
                            .clicked()
                        {
                            if selected {
                                draft.gate.clear();
                            } else {
                                draft.gate.clone_from(&v.endpoint);
                                draft.chain.clear();
                            }
                        }
                        ui.add_sized(
                            [36., HEIGHT],
                            Label::new(RichText::new(&v.country).color(PURPLE)),
                        );
                        ui.add_sized([145., HEIGHT], Label::new(&v.name).truncate())
                            .on_hover_text(&v.name);
                        ui.add_sized([88., HEIGHT], Label::new(RichText::new(ping).color(color)));
                        ui.add(Label::new(RichText::new(&v.endpoint).monospace()).truncate())
                            .on_hover_text(&v.endpoint);
                    });
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::App as _;

    #[test]
    fn gate_selection_is_visible_and_reversible_in_place() {
        let ctx = Context::default();
        let (tx, _) = mpsc::channel();
        let settings = Profile {
            updates: false,
            bridge_updates: false,
            ..Default::default()
        };
        let mut app = App::new(
            &eframe::CreationContext::_new_kittest(ctx.clone()),
            settings,
            std::env::temp_dir().join("DeltaTorX UI test/settings.json"),
            tx,
            Default::default(),
            false,
            true,
        );
        app.edit();
        app.page = 7;
        app.draft.exit = "NL".into();
        app.directory.checked = Some(Instant::now());
        app.directory.cached = true;
        let hosts = (0..500)
            .map(|i| format!("test-{i}.opengw.net:443"))
            .collect::<Vec<_>>()
            .join("\n");
        app.directory
            .set(parse(&format!("=== Japan (JP) ===\n{hosts}"), false), false);
        let draw = |app: &mut App, events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(rect(0., 0., 780., 580.)),
                    events,
                    ..Default::default()
                },
                |ctx| app.update(ctx, &mut eframe::Frame::_new_kittest()),
            )
        };
        for (button, expected) in [("Choose", "test-0.opengw.net:443"), ("Deselect", "")] {
            let frame = draw(&mut app, vec![]);
            let buttons: Vec<_> = frame
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    Shape::Text(t) if t.galley.text() == button => {
                        Some((t.visual_bounding_rect(), clipped.clip_rect))
                    }
                    _ => None,
                })
                .collect();
            assert!(!buttons.is_empty() && buttons.len() < 10);
            let (text, clip) = buttons[0];
            assert!(
                clip.contains_rect(text.expand(3.)),
                "{button}: {text:?}, clip {clip:?}"
            );
            let pos = text.center();
            for pressed in [true, false] {
                draw(
                    &mut app,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            assert_eq!(app.draft.gate, expected);
            assert!(app.settings && app.page == 7);
            assert_eq!(app.draft.exit, "NL");
            assert!(app.cfg.gate.is_empty());
        }
    }

    #[test]
    fn finished_checks_sort_all_rows_and_keep_failures_last() {
        let mut dir = Directory::default();
        let entries = parse("a.opengw.net\nb.opengw.net\nc.opengw.net", false);
        let (tx, results) = mpsc::channel();
        for (server, ms) in entries.iter().zip([Some(70), None, Some(32)]) {
            tx.send((server.endpoint.clone(), ms)).unwrap();
        }
        dir.set(entries, false);
        dir.pings = Some(Pings {
            queue: Default::default(),
            results,
        });
        let ctx = Context::default();
        dir.poll_pings(&ctx, true, None);
        assert_eq!(dir.entries[0].endpoint, "a.opengw.net:443");
        drop(tx);
        dir.poll_pings(&ctx, true, None);
        assert!(dir.pings.is_none());
        assert_eq!(dir.entries[0].endpoint, "c.opengw.net:443");
        assert_eq!(dir.entries[2].endpoint, "b.opengw.net:443");
    }
}
