use crate::{Command, Profile, Snapshot, VERSION};
use deltatorx_core::{Mode, Phase, Split, Transport};
use eframe::egui::{Color32 as C, *};
use std::f32::consts::{PI, TAU};
use std::path::PathBuf;
use std::sync::{mpsc::Sender, Arc, Mutex};
use std::time::{Duration, Instant};

const BG: C = C::from_rgb(12, 15, 24);
const CARD: C = C::from_rgb(21, 26, 40);
const BORDER: C = C::from_rgb(41, 49, 69);
const WHITE: C = C::from_rgb(235, 240, 252);
const MUTED: C = C::from_rgb(148, 162, 188);
const PURPLE: C = C::from_rgb(164, 145, 255);
const MINT: C = C::from_rgb(66, 221, 184);
const GOLD: C = C::from_rgb(252, 193, 101);
const RED: C = C::from_rgb(255, 131, 144);

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn label(p: &Painter, x: f32, y: f32, s: &str, size: f32, c: C) {
    p.text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        s,
        FontId::proportional(size),
        c,
    );
}
fn mid(p: &Painter, x: f32, y: f32, s: &str, size: f32, c: C) {
    p.text(
        pos2(x, y),
        Align2::CENTER_CENTER,
        s,
        FontId::proportional(size),
        c,
    );
}
fn line(p: &Painter, a: Pos2, b: Pos2, width: f32, c: C) {
    p.line_segment([a, b], Stroke::new(width, c));
}
fn panel(p: &Painter, r: Rect, radius: u8, fill: C, edge: C) {
    p.rect_filled(r, radius, fill);
    p.rect_stroke(r, radius, Stroke::new(1.0_f32, edge), StrokeKind::Inside);
}
fn click(ui: &mut Ui, r: Rect, id: &str, enabled: bool) -> Response {
    let response = ui.interact(
        r,
        ui.id().with(id),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}
fn button(ui: &mut Ui, r: Rect, id: &str, title: &str, enabled: bool, selected: bool) -> bool {
    let hit = click(ui, r, id, enabled);
    let hover = hit.hovered() && enabled;
    let color = if !enabled {
        MUTED
    } else if selected {
        PURPLE
    } else {
        WHITE
    };
    panel(
        ui.painter(),
        r,
        10,
        if selected || hover {
            C::from_rgb(40, 36, 68)
        } else {
            CARD
        },
        if selected || hover { PURPLE } else { BORDER },
    );
    mid(ui.painter(), r.center().x, r.center().y, title, 14., color);
    enabled && hit.clicked()
}
fn arc(p: &Painter, center: Pos2, r: f32, start: f32, len: f32, width: f32, color: C) {
    let pts = (0..=96)
        .map(|i| center + Vec2::angled(start + len * i as f32 / 96.) * r)
        .collect::<Vec<_>>();
    p.add(Shape::line(pts, Stroke::new(width, color)));
}
fn mark(p: &Painter, c: Pos2, scale: f32) {
    let a = c + vec2(0., -13.) * scale;
    let b = c + vec2(-14., 11.) * scale;
    let d = c + vec2(14., 11.) * scale;
    line(p, a, b, 3.8 * scale, PURPLE);
    line(p, b, d, 3.8 * scale, PURPLE);
    line(p, a, d, 3.8 * scale, MINT);
    line(
        p,
        c + vec2(-3., 4.) * scale,
        c + vec2(3., 4.) * scale,
        3. * scale,
        WHITE,
    );
}
fn bytes(n: u64) -> String {
    let mut x = n as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if x < 1024. {
            return if unit == "B" {
                format!("{n} B")
            } else {
                format!("{x:.1} {unit}")
            };
        }
        x /= 1024.;
    }
    format!("{x:.1} TB")
}
fn elapsed(started: Option<Instant>) -> String {
    let s = started.map(|t| t.elapsed().as_secs()).unwrap_or_default();
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

#[path = "circuit_view.rs"]
mod circuit_view;
#[path = "directory.rs"]
mod directory;

pub struct App {
    map: circuit_view::Map,
    directory: directory::Directory,
    cfg: Profile,
    draft: Profile,
    port: String,
    settings: bool,
    file: PathBuf,
    tx: Sender<Command>,
    shared: Arc<Mutex<Snapshot>>,
    error: String,
    copied: Option<Instant>,
    preview: bool,
    frame: u32,
    idle_test: Option<Instant>,
    page: usize,
    region: usize,
    maintenance: crate::maintenance::Maintenance,
    apps: Vec<String>,
    query: String,
    log_query: String,
    active_port: u16,
    #[cfg(windows)]
    tray: Option<crate::desktop::Tray>,
    #[cfg(target_os = "linux")]
    pub link: Option<crate::linux::Link>,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        settings: Profile,
        file: PathBuf,
        tx: Sender<Command>,
        shared: Arc<Mutex<Snapshot>>,
        preview: bool,
        idle_test: bool,
    ) -> Self {
        let mut visuals = Visuals::dark();
        visuals.override_text_color = Some(WHITE);
        visuals.selection.bg_fill = C::from_rgb(83, 68, 156);
        visuals.extreme_bg_color = C::from_rgb(9, 12, 22);
        visuals.widgets.inactive.weak_bg_fill = CARD;
        visuals.widgets.inactive.bg_fill = CARD;
        visuals.widgets.hovered.weak_bg_fill = C::from_rgb(40, 36, 68);
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, PURPLE);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.5_f32, PURPLE);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        cc.egui_ctx.set_theme(Theme::Dark);
        cc.egui_ctx.set_visuals(visuals);
        Self {
            #[cfg(windows)]
            tray: if preview || idle_test {
                None
            } else {
                crate::desktop::Tray::new(cc, settings.tray)
            },
            #[cfg(target_os = "linux")]
            link: None,
            map: Default::default(),
            directory: Default::default(),
            cfg: settings.clone(),
            draft: settings.clone(),
            port: settings.port.to_string(),
            settings: false,
            maintenance: crate::maintenance::Maintenance::new(file.parent().unwrap().to_path_buf()),
            active_port: settings.port,
            page: 0,
            region: 0,
            apps: Vec::new(),
            query: String::new(),
            log_query: String::new(),
            file,
            tx,
            shared,
            error: String::new(),
            copied: None,
            preview,
            idle_test: idle_test.then(Instant::now),
            frame: 0,
        }
    }

    fn save(&mut self, cfg: Profile) -> bool {
        let tmp = self.file.with_extension("tmp");
        let store = || -> std::io::Result<()> {
            #[cfg(target_os = "linux")]
            if let Some(link) = &self.link {
                return link.save(&self.cfg, &cfg);
            }
            cfg.validate()?;
            std::fs::write(&tmp, serde_json::to_vec_pretty(&cfg)?)?;
            #[cfg(windows)]
            if cfg.startup != self.cfg.startup {
                crate::desktop::set_startup(cfg.startup)?
            }
            #[cfg(not(windows))]
            std::fs::rename(tmp, &self.file)?;
            #[cfg(windows)]
            if let Err(e) = std::fs::rename(tmp, &self.file) {
                if cfg.startup != self.cfg.startup {
                    let _ = crate::desktop::set_startup(self.cfg.startup);
                }
                return Err(e);
            }
            Ok(())
        };
        match store() {
            Ok(()) => {
                self.cfg = cfg;
                self.error.clear();
                true
            }
            Err(e) => {
                self.error = e.to_string();
                false
            }
        }
    }

    fn tray_available(&self) -> bool {
        #[cfg(windows)]
        {
            self.tray.is_some()
        }
        #[cfg(target_os = "linux")]
        {
            self.link.as_ref().is_some_and(|link| link.tray)
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            false
        }
    }

    fn edit(&mut self) {
        self.draft = self.cfg.clone();
        self.port = self.cfg.port.to_string();
        self.error.clear();
        self.settings = true;
        self.page = 0;
    }

    fn home(&mut self, ui: &mut Ui, w: f32, h: f32, s: &Snapshot) {
        let p = ui.painter().clone();
        let online = s.phase == Phase::Online;
        let pending = s.phase == Phase::Connecting;
        let idle = matches!(s.phase, Phase::Idle | Phase::Error);
        let accent = match s.phase {
            Phase::Online => MINT,
            Phase::Connecting | Phase::Stopping => GOLD,
            Phase::Error | Phase::Blocked => RED,
            Phase::Idle => PURPLE,
        };
        let start = 0.514 * w;
        let width = w - start - 30.;
        let base = h - 132.;
        let y = if s.phase == Phase::Error || !self.error.is_empty() {
            81.
        } else {
            96. + (base - 462.) * 0.35
        };
        label(&p, start, y, "CONNECTION MODE", 12., MUTED);
        for (i, (mode, name, desc)) in [
            (
                Mode::System,
                "System proxy",
                if cfg!(windows) {
                    "Apps that use Windows proxy settings"
                } else {
                    "Apps using GNOME or Plasma proxy settings"
                },
            ),
            (
                Mode::Tunnel,
                "Full tunnel",
                if s.locked {
                    "Kill Switch active"
                } else if self.cfg.kill_switch {
                    "Kill Switch on next connection"
                } else {
                    if cfg!(windows) {
                        "TCP and DNS · Windows requests access"
                    } else {
                        "TCP and DNS · polkit authorization"
                    }
                },
            ),
            (
                Mode::Socks,
                "Local SOCKS5",
                "Only apps you configure manually",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let r = rect(start, y + 22. + i as f32 * 76., width, 66.);
            let hit = click(ui, r, name, idle);
            let selected = self.cfg.mode == mode;
            let col = if selected { PURPLE } else { MUTED };
            panel(
                &p,
                r,
                14,
                if selected {
                    C::from_rgb(34, 31, 57)
                } else {
                    CARD
                },
                if selected {
                    C::from_rgb(120, 98, 208)
                } else if idle && hit.hovered() {
                    MUTED
                } else {
                    BORDER
                },
            );
            let c = pos2(start + 29., r.center().y);
            match mode {
                Mode::System => {
                    p.rect_stroke(
                        Rect::from_center_size(c - vec2(0., 2.), vec2(22., 15.)),
                        3,
                        Stroke::new(1.7_f32, col),
                        StrokeKind::Inside,
                    );
                    line(&p, c + vec2(0., 5.), c + vec2(0., 9.), 1.8, col);
                    line(&p, c + vec2(-6., 9.), c + vec2(6., 9.), 1.8, col);
                }
                Mode::Tunnel => {
                    let points = [
                        (0., -11.),
                        (10., -7.),
                        (9., 3.),
                        (6., 7.),
                        (0., 11.),
                        (-6., 7.),
                        (-9., 3.),
                        (-10., -7.),
                        (0., -11.),
                    ];
                    p.add(Shape::line(
                        points.iter().map(|(x, y)| c + vec2(*x, *y)).collect(),
                        Stroke::new(1.8_f32, col),
                    ));
                    p.circle_filled(c, 2.4, col);
                }
                Mode::Socks => {
                    for x in [-8., 0., 8.] {
                        p.circle_stroke(c + vec2(x, 0.), 2.5, Stroke::new(1.6_f32, col));
                    }
                }
            }
            label(&p, start + 55., c.y - 10., name, 17., WHITE);
            label(&p, start + 55., c.y + 12., desc, 13., MUTED);
            let radio = pos2(r.right() - 24., c.y);
            p.circle_stroke(radio, 8., Stroke::new(1.5_f32, col));
            if selected {
                p.circle_filled(radio, 4.5, col);
            }
            if idle && hit.clicked() {
                let mut next = self.cfg.clone();
                next.mode = mode;
                self.save(next);
            }
        }

        let r = rect(start, y + 266., width, 78.);
        let edit = click(ui, r, "edit-route", idle);
        panel(
            &p,
            r,
            14,
            CARD,
            if idle && edit.hovered() {
                PURPLE
            } else {
                BORDER
            },
        );
        label(
            &p,
            r.left() + 18.,
            r.top() + 21.,
            "TOR TRANSPORT",
            11.,
            MUTED,
        );
        let mut transport = self.cfg.transport.label().to_string();
        if self.cfg.exit.len() > 10 {
            transport += "   ·   Multiple exits";
        } else if !self.cfg.exit.is_empty() {
            transport += &format!("   ·   {}", self.cfg.exit.to_uppercase());
        }
        if !self.cfg.gate.is_empty() {
            transport += "   ·   SSTP";
        } else if !self.cfg.chain.is_empty() {
            transport += "   ·   +1 hop";
        }
        label(&p, r.left() + 18., r.top() + 49., &transport, 17., WHITE);
        let d = r.right_center() - vec2(26., 0.);
        line(&p, d - vec2(4., 6.), d + vec2(2., 0.), 2., PURPLE);
        line(&p, d + vec2(2., 0.), d + vec2(-4., 6.), 2., PURPLE);
        if edit.clicked() && idle {
            self.edit();
        }

        let x = start / 2.;
        let cy = y + 135.;
        let center = pos2(x, cy);
        let power = click(
            ui,
            Rect::from_center_size(center, Vec2::splat(177.)),
            "power",
            s.phase != Phase::Stopping,
        );
        let glow = accent;
        for i in (0..6).rev() {
            p.circle_filled(center, 86. + i as f32 * 8.5, glow.gamma_multiply(0.025));
        }
        let max = s.candidates.iter().map(|(_, n)| *n).max().unwrap_or(0);
        for i in 0..60 {
            let v = Vec2::angled(i as f32 * TAU / 60. - PI / 2.);
            let color = if (pending && i * 100 < max as i32 * 60) || online {
                accent
            } else {
                C::from_rgb(62, 67, 92)
            };
            line(
                &p,
                center + v * 102.,
                center + v * (if i % 5 == 0 { 111. } else { 106. }),
                1.6,
                color,
            );
        }
        p.circle_filled(
            center,
            89.,
            if power.hovered() {
                C::from_rgb(37, 36, 64)
            } else {
                C::from_rgb(21, 23, 39)
            },
        );
        p.circle_stroke(
            center,
            89.,
            Stroke::new(2.0_f32, accent.gamma_multiply(0.45)),
        );
        if pending {
            // Drive only the visible ring at the display refresh rate. Tor's
            // slower status polling (including Economy mode) is independent.
            let visible = !ui.input(|i| i.viewport().minimized == Some(true));
            #[cfg(windows)]
            let visible = visible && self.tray.as_ref().is_none_or(|tray| tray.visible());
            if visible {
                ui.ctx().request_repaint();
            }
            let angle = ui.input(|i| (i.time * 3.0) % std::f64::consts::TAU) as f32;
            arc(&p, center, 89., angle, 1.4, 4., accent);
            mid(&p, x, cy, &format!("{max}%"), 32., accent);
        } else {
            p.circle_stroke(
                center,
                81.,
                Stroke::new(1.0_f32, accent.gamma_multiply(0.17)),
            );
            arc(&p, center, 34., -PI / 2. + 0.52, TAU - 1.04, 6., accent);
            line(
                &p,
                center - vec2(0., 42.),
                center - vec2(0., 6.),
                6.,
                accent,
            );
        }
        let action = match s.phase {
            Phase::Idle => "Connect",
            Phase::Error => "Retry",
            Phase::Blocked => "Disconnect",
            Phase::Connecting => "Cancel",
            Phase::Stopping => "Disconnecting",
            Phase::Online => "Disconnect",
        };
        mid(&p, x, cy + 151., action, 28., WHITE);
        let subtitle = if s.phase == Phase::Blocked {
            "Kill Switch is blocking traffic".into()
        } else if s.gate_pending {
            "Connecting to VPN Gate…".into()
        } else if pending && s.measuring {
            "Verifying HTTPS through the route…".into()
        } else if online {
            format!(
                "{}   ·   {}",
                s.transport.unwrap_or_default().label(),
                elapsed(s.started)
            )
        } else if pending {
            s.candidates
                .iter()
                .take(3)
                .map(|(t, n)| format!("{} {n}%", t.label()))
                .collect::<Vec<_>>()
                .join("   ·   ")
        } else if s.phase == Phase::Stopping {
            "Restoring network settings".into()
        } else if self.cfg.transport == Transport::Auto {
            if self.cfg.racers.len() > 3 {
                format!("{} automatic transports", self.cfg.racers.len())
            } else {
                self.cfg
                    .racers
                    .iter()
                    .map(|t| t.label())
                    .collect::<Vec<_>>()
                    .join("   ·   ")
            }
        } else {
            format!("Via {}", self.cfg.transport.label())
        };
        mid(
            &p,
            x,
            cy + 184.,
            &subtitle,
            14.,
            if online || pending { accent } else { MUTED },
        );
        if power.clicked() && !self.preview {
            self.error.clear();
            if idle {
                if self.save(self.cfg.clone()) {
                    self.active_port = self.cfg.port;
                    self.shared.lock().unwrap().phase = Phase::Connecting;
                    let _ = self.tx.send(Command::Start(self.cfg.clone()));
                    ui.ctx().request_repaint();
                }
            } else if pending || online || s.phase == Phase::Blocked {
                let _ = self.tx.send(Command::Stop);
            }
        }

        let message = if !self.error.is_empty() {
            &self.error
        } else {
            &s.message
        };
        if !message.is_empty() {
            let galley = p.layout(message.to_string(), FontId::proportional(14.), RED, w - 80.);
            let area = rect(
                30.,
                base - galley.size().y - 19.,
                w - 60.,
                galley.size().y + 14.,
            );
            panel(
                &p,
                area,
                9,
                C::from_rgb(50, 25, 37),
                RED.gamma_multiply(0.5),
            );
            p.galley(
                pos2((w - galley.size().x) / 2., area.top() + 7.),
                galley,
                RED,
            );
        }
        let card = rect(30., base, w - 60., 103.);
        panel(&p, card, 17, CARD, BORDER);
        let cell = card.width() / 4.;
        for i in 1..4 {
            let cx = 30. + cell * i as f32;
            line(&p, pos2(cx, base + 22.), pos2(cx, base + 81.), 1., BORDER);
        }
        let latency = if s.pinging {
            "Testing…".to_string()
        } else if let Some(ms) = s.ping_ms {
            format!("{ms} ms")
        } else if online {
            "N/A".into()
        } else {
            "—".into()
        };
        let local = format!(
            "127.0.0.1:{}",
            if online {
                self.active_port
            } else {
                self.cfg.port
            }
        );
        if online {
            let https = if s.measuring {
                "HTTPS …".to_string()
            } else if let Some(ms) = s.https_ms {
                format!("HTTPS {ms} ms")
            } else {
                "HTTPS N/A".to_string()
            };
            label(&p, 50. + cell * 2., base + 85., &https, 12., MUTED);
            if let Some(ip) = s.ip {
                let country = s.country.as_deref().unwrap_or("Exit");
                mid(&p, x, cy + 207., &format!("{country}   {ip}"), 12., MUTED);
            }
            for (i, speed) in [s.down_speed, s.up_speed].into_iter().enumerate() {
                label(
                    &p,
                    50. + cell * i as f32,
                    base + 85.,
                    &format!("{}/s", bytes(speed)),
                    12.,
                    MUTED,
                );
            }
        }
        for (i, (name, value)) in [
            ("DOWNLOADED", bytes(s.read)),
            ("UPLOADED", bytes(s.written)),
            ("TCP PING", latency),
            ("LOCAL PROXY", local.clone()),
        ]
        .into_iter()
        .enumerate()
        {
            let xx = 50. + cell * i as f32;
            label(
                &p,
                xx,
                base + 29.,
                name,
                12.,
                match i {
                    0 => MINT,
                    1 => PURPLE,
                    _ => MUTED,
                },
            );
            label(
                &p,
                xx,
                base + 64.,
                &value,
                if i == 3 {
                    16.
                } else if i == 2 {
                    18.
                } else {
                    21.
                },
                WHITE,
            );
        }
        let ping = rect(30. + cell * 3. - 73., base + 14., 60., 30.);
        if button(
            ui,
            ping,
            "ping",
            "Test",
            online && !s.measuring && !s.pinging,
            false,
        ) {
            let _ = self.tx.send(Command::Ping);
        }
        let copy = rect(card.right() - 70., base + 14., 57., 30.);
        let copied = self.copied.is_some_and(|t| t.elapsed().as_secs() < 2);
        if button(
            ui,
            copy,
            "copy",
            if copied { "Done" } else { "Copy" },
            true,
            false,
        ) {
            ui.ctx().copy_text(local);
            self.copied = Some(Instant::now());
            ui.ctx().request_repaint_after(Duration::from_secs(2));
        }
    }

    fn updates(&mut self, ui: &mut Ui, network: bool, port: Option<u16>) {
        use crate::maintenance::Stage;
        section(ui, "Application updates");
        help(
            ui,
            &format!(
                "Installed version   ·   {VERSION}   ·   {} {}",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
        );
        ui.checkbox(&mut self.draft.updates, "Check GitHub for updates daily");
        help(ui, "Downloads use your local proxy when connected and contact GitHub directly when disconnected.");
        let maintenance = &mut self.maintenance;
        if let Some(job) = &maintenance.transfer {
            let (phase, count) = match job.stage {
                Stage::Download(n) => ("Downloading package", n),
                Stage::Verify(n) => ("Verifying SHA-256", n),
            };
            let fraction = count as f32 / job.size as f32;
            ui.horizontal(|ui| {
                let title = if job.cancelling() {
                    "Cancelling…"
                } else {
                    "Cancel download"
                };
                if ui
                    .add_enabled(!job.cancelling(), Button::new(title))
                    .clicked()
                {
                    job.cancel();
                }
                ui.colored_label(
                    MINT,
                    format!(
                        "{phase}   ·   {}%   ·   {} / {}   ·   {} s",
                        count * 100 / job.size,
                        bytes(count),
                        bytes(job.size),
                        job.started.elapsed().as_secs()
                    ),
                );
            });
            ui.add(ProgressBar::new(fraction).fill(PURPLE).desired_height(10.));
        } else {
            ui.horizontal_wrapped(|ui| {
                let enabled = network && !maintenance.checking;
                if ui.add_enabled(enabled, Button::new("Check now")).clicked() {
                    maintenance.check(ui.ctx(), port);
                }
                if let Some(upd) = &maintenance.update {
                    let label = format!("Download {}", upd.tag);
                    if ui.add_enabled(enabled, Button::new(label)).clicked() {
                        maintenance.download(ui.ctx(), port);
                    }
                }
                if let Some(path) = &maintenance.installer {
                    if ui
                        .button(if cfg!(windows) {
                            "Show installer"
                        } else {
                            "Show archive"
                        })
                        .clicked()
                    {
                        show_folder(path.parent().unwrap());
                    }
                }
            });
            if !maintenance.info.is_empty() {
                ui.colored_label(WHITE, &maintenance.info);
            }
            if maintenance.installer.is_some() {
                help(
                    ui,
                    if cfg!(target_os = "linux") {
                        "Quit DeltaTorX from the tray or run deltatorx-cli --quit, then extract the archive and run install.sh."
                    } else if self.tray_available() {
                        "Choose Show installer, then right-click the tray icon and select Quit before running setup."
                    } else {
                        "Choose Show installer and close DeltaTorX before running setup."
                    },
                );
            }
        }
        ui.hyperlink_to(
            "View releases on GitHub",
            "https://github.com/horvickk/DeltaTorX/releases/latest",
        );
        help(ui, "Only packages matching the published size and SHA-256 are saved. Installation always requires your action.");
    }

    fn preferences(&mut self, ui: &mut Ui, w: f32, h: f32, s: &Snapshot) {
        let p = ui.painter().clone();
        let online = s.phase == Phase::Online;
        let idle = matches!(s.phase, Phase::Idle | Phase::Error);
        let port = online.then_some(self.active_port);
        let root = self.file.parent().unwrap().to_path_buf();
        let tabs = [
            "General",
            "Bridges",
            "Routes",
            "Apps",
            "Tor config",
            "Activity",
            "Updates",
            "VPN Gate",
        ];
        let tw = (w - 60. - 7. * 8.) / 8.;
        for (i, t) in tabs.iter().enumerate() {
            if button(
                ui,
                rect(30. + (tw + 8.) * i as f32, 91., tw, 36.),
                t,
                t,
                true,
                i == self.page,
            ) {
                self.page = i;
                self.error.clear();
            }
        }
        let area = rect(30., 148., w - 60., h - 273.);
        ui.scope_builder(UiBuilder::new().max_rect(area),|ui|{
            ui.set_clip_rect(area.expand2(vec2(3., 0.)));
            ui.spacing_mut().item_spacing=vec2(10.,10.);
            ui.spacing_mut().interact_size.y=26.;
            ui.spacing_mut().button_padding=vec2(10.,6.);
            ui.style_mut().override_font_id=Some(FontId::proportional(15.));
            ui.visuals_mut().selection.bg_fill=C::from_rgb(77,59,135);
            if self.page == 7 {
                self.directory.show(ui, &mut self.draft, &root, (idle || online) && !self.preview, port);
                return;
            }
            ScrollArea::vertical().id_salt(("settings",self.page)).auto_shrink([false,false]).show(ui,|ui|{
                ui.set_width(area.width()-16.);
                if !idle && self.page<5 { help(ui,"Only exit preferences apply immediately. Other changes take effect after reconnecting."); }
                match self.page{
                    0=>{
                        ui.columns(2,|col|{
                            let left=&mut col[0];
                            section(left,"Connection");
                            caption(left,"TOR TRANSPORT");
                            ComboBox::from_id_salt("transport").width(left.available_width()-12.).height(340.).selected_text(self.draft.transport.label()).show_ui(left,|ui|{
                                for k in [Transport::Auto,Transport::Combined,Transport::Fresh,Transport::Direct,Transport::Vanilla,Transport::Obfs4,Transport::WebTunnel,Transport::Snowflake,Transport::Meek,Transport::Dnstt,Transport::Custom]{
                                    ui.selectable_value(&mut self.draft.transport,k,k.label());
                                }
                            });
                            caption(left,"EXIT COUNTRIES");
                            edit_line(left,&mut self.draft.exit,"Auto  ·  e.g. DE, NL");
                            help(left,"Two-letter country codes, separated by commas. Leave blank for any exit.");
                            if online{
                                if let Some(ip)=s.ip {left.colored_label(MINT,format!("Current exit   {ip}"));}
                            }
                            caption(left,"LOCAL PROXY PORT");
                            edit_line(left,&mut self.port,"9050");
                            let right=&mut col[1];
                            section(right,"Session");
                            right.checkbox(&mut self.draft.economy,"Economy mode");
                            help(right,"Start one transport first. Allow at most two at a time and reduce background polling.");
                            right.checkbox(&mut self.draft.memory,"Remember working bridges");
                            right.checkbox(&mut self.draft.recovery,"Retry after connection failure");
                            right.checkbox(&mut self.draft.startup,if cfg!(windows) {"Launch at Windows sign-in"}else{"Launch at desktop login"});
                            right.add_enabled(self.draft.startup, Checkbox::new(&mut self.draft.tray,if cfg!(windows) {"Start in tray at Windows sign-in"}else{"Start in tray at login"}));
                            right.checkbox(&mut self.draft.kill_switch,"Kill Switch  ·  Full tunnel only");
                            help(right,"Block direct traffic during a session and recovery. Disconnect or quit to restore access.");
                            if !self.preview && !self.tray_available(){
                                right.colored_label(GOLD,if cfg!(windows) {"Tray unavailable. The app will start on the taskbar."}else{"No tray host. Reopen with deltatorx or stop with deltatorx-cli --off."});
                            }
                        });
                    }
                    1=>{
                        section(ui,"Bridges & automatic selection");
                        caption(ui,"AUTO TRANSPORTS");
                        ui.horizontal_wrapped(|ui|{
                            for t in Transport::RACERS{
                                let mut on=self.draft.racers.contains(&t);
                                if ui.checkbox(&mut on,t.label()).changed(){
                                    if on {self.draft.racers.push(t)}
                                    else if self.draft.racers.len()>1{self.draft.racers.retain(|v|*v!=t)}
                                }
                            }
                        });
                        help(ui,"Combined mixes vanilla, obfs4 and WebTunnel. Fresh uses the 72-hour lists. Auto tries the selected transports.");
                        ui.horizontal_wrapped(|ui|{
                            ui.checkbox(&mut self.draft.bridge_updates,"Refresh daily while connected");
                            if ui.add_enabled(!self.maintenance.refreshing && (idle||online),Button::new("Refresh now")).clicked(){self.maintenance.refresh(ui.ctx(),port)}
                            if ui.button("Copy working bridges").clicked(){
                                if let Ok(text)=std::fs::read_to_string(root.join("working.txt")){
                                    ui.ctx().copy_text(text);self.maintenance.lists="Working bridges copied.".into();
                                }else{self.maintenance.lists="No confirmed bridges yet.".into();}
                            }
                        });
                        if !self.maintenance.lists.is_empty(){help(ui,&self.maintenance.lists);}
                        caption(ui,"CUSTOM BRIDGES");
                        multiline(ui,&mut self.draft.custom_bridge,"One bridge per line. Supports mixed transports.",4);
                        ui.horizontal_wrapped(|ui|{
                            if ui.button("Use custom list").clicked(){self.draft.transport=Transport::Custom}
                            if ui.button("Clear memory").clicked(){
                                for name in ["winner.json","working.txt"]{let _=std::fs::remove_file(root.join(name));}
                                self.maintenance.lists="Saved bridge memory cleared.".into();
                            }
                            help(ui,&format!("Selected transport   ·   {}",self.draft.transport.label()));
                        });
                    }
                    2=>{
                        section(ui,"Routing rules");
                        help(ui,"The first matching rule wins. Use proxy, bypass or block. Bypass sends matching traffic outside Tor. Unmatched TCP uses the selected chain.");
                        let presets=deltatorx_core::PRESETS;
                        ui.horizontal_wrapped(|ui|{
                            ComboBox::from_id_salt("region").selected_text(presets[self.region].0).show_ui(ui,|ui|{
                                for(i,(name,_,_)) in presets.iter().enumerate(){ui.selectable_value(&mut self.region,i,*name);}
                            });
                            if ui.button("Add country bypass").clicked(){
                                let (_,code,rules)=presets[self.region];
                                for r in format!("domain:{code} geoip:{code} {rules}").split_whitespace(){add_rule(&mut self.draft.routes,&format!("bypass {r}"))}
                            }
                            if ui.button("Block ads").clicked(){add_rule(&mut self.draft.routes,"block geosite:category-ads-all");}
                        });
                        ui.horizontal_wrapped(|ui|{
                            for (name,rule) in [("Local network","bypass ip:192.168.0.0/16"),("BitTorrent","bypass protocol:bittorrent"),("Block QUIC","block protocol:quic") ]{
                                if ui.button(name).clicked(){add_rule(&mut self.draft.routes,rule)}
                            }
                        });
                        multiline(ui,&mut self.draft.routes,"block domain:ads.example\nproxy full:example.org\nbypass ip:192.168.0.0/16",7);
                        help(ui,"One per line. Filters include domain, full, keyword, regexp, geoip, geosite, ip, port and protocol. Use # for comments. Split tunneling takes priority.");
                    }
                    3=>{
                        section(ui,"Split tunneling");
                        ui.horizontal_wrapped(|ui|{
                            for (v,t) in [(Split::Off,"Off"),(Split::Bypass,"Bypass selected"),(Split::Only,"Only selected use Tor")]{
                                ui.selectable_value(&mut self.draft.split,v,t);
                            }
                        });
                        help(ui,"Full Tunnel only. Bypassed apps connect directly. With Only selected, all other apps use your normal connection.");
                        if let Some(paths)=ui.ctx().input(|i|(!i.raw.dropped_files.is_empty()).then(||i.raw.dropped_files.clone())){
                            for f in paths{
                                if let Some(name)=f.path.as_ref().and_then(|p|p.file_name()).and_then(|s|s.to_str()){
                                    if !cfg!(windows) || name.to_ascii_lowercase().ends_with(".exe"){toggle_app(&mut self.draft.processes,name,true)}
                                }
                            }
                        }
                        multiline(ui,&mut self.draft.processes,if cfg!(windows) {"Drop .exe files here or enter one file name per line, e.g. firefox.exe"}else{"Drop executables or enter one name per line, e.g. firefox"},3);
                        ui.horizontal(|ui|{
                            if ui.button("List running apps").clicked(){self.apps=running_apps();}
                            edit_line(ui,&mut self.query,"Search…");
                        });
                        let q=self.query.to_lowercase();
                        ui.horizontal_wrapped(|ui|{
                            for name in self.apps.iter().filter(|x|x.to_lowercase().contains(&q)){
                                let selected=self.draft.processes.lines().any(|a|same_app(a.trim(),name));
                                if ui.selectable_label(selected,name).clicked(){toggle_app(&mut self.draft.processes,name,!selected)}
                            }
                        });
                    }
                    4=>{
                        section(ui,"Tor configuration");
                        help(ui,"One tuning directive per line. The client manages listeners, files, authentication and transport programs. Settings are checked before use.");
                        multiline(ui,&mut self.draft.template,"MaxCircuitDirtiness 600",10);
                        if ui.button("Reset Tor settings").clicked(){self.draft.template=deltatorx_core::DEFAULT_TORRC.to_string();}
                    }
                    5=>{
                        section(ui,"Connection log");
                        ui.horizontal_wrapped(|ui|{
                            ui.checkbox(&mut self.draft.logging,"Record session events");
                            if ui.button("Copy log").clicked(){ui.ctx().copy_text(s.log.join("\n"))}
                            if ui.button("Clear").clicked(){self.shared.lock().unwrap().log=Default::default();}
                        });
                        help(ui,"Last 128 events in memory. Timestamps use UTC. Remote addresses and bridge credentials are omitted.");
                        edit_line(ui,&mut self.log_query,"Filter by transport or message…");
                        let q=self.log_query.to_lowercase();
                        if s.log.is_empty(){help(ui,"No events yet. Connect to see progress here.")}
                        for l in s.log.iter().rev().filter(|x|x.to_lowercase().contains(&q)){
                            ui.monospace(l);
                        }
                    }
                    _=>self.updates(ui,idle||online,port),
                }
            });
        });
        if !self.error.is_empty() {
            label(
                &p,
                30.,
                h - 109.,
                &self.error.chars().take(94).collect::<String>(),
                14.,
                RED,
            );
        }
        line(&p, pos2(30., h - 89.), pos2(w - 32., h - 89.), 1., BORDER);
        if button(
            ui,
            rect(30., h - 67., 144., 40.),
            "defaults",
            "Reset defaults",
            true,
            false,
        ) {
            self.draft = Profile::default();
            self.draft.mode = self.cfg.mode;
            self.port = self.draft.port.to_string();
            self.error.clear();
        }
        if button(
            ui,
            rect(w - 288., h - 67., 110., 40.),
            "cancel",
            "Cancel",
            true,
            false,
        ) || ui.input(|i| i.key_pressed(Key::Escape))
        {
            self.settings = false;
            self.error.clear();
        }
        if button(
            ui,
            rect(w - 165., h - 67., 133., 40.),
            "apply",
            "Save settings",
            true,
            true,
        ) {
            self.draft.port = self.port.trim().parse().unwrap_or_default();
            self.draft.exit = self.draft.exit.trim().to_ascii_uppercase();
            self.draft.chain = self.draft.chain.trim().to_owned();
            self.draft.custom_bridge = self.draft.custom_bridge.trim().to_owned();
            let switch = online && self.cfg.exit != self.draft.exit;
            if self.save(self.draft.clone()) {
                if switch {
                    let _ = self.tx.send(Command::Exit(self.cfg.exit.clone()));
                }
                self.settings = false;
            }
        }
    }
}

fn section(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(22.).color(WHITE));
    ui.add_space(2.);
}
fn caption(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.).color(PURPLE));
}
fn help(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(14.).color(MUTED));
}
fn edit_line(ui: &mut Ui, s: &mut String, hint: &str) -> Response {
    ui.add(
        TextEdit::singleline(s)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(10, 8))
            .hint_text(hint),
    )
}
fn multiline(ui: &mut Ui, s: &mut String, hint: &str, rows: usize) {
    ui.add(
        TextEdit::multiline(s)
            .desired_width(f32::INFINITY)
            .desired_rows(rows)
            .font(TextStyle::Monospace)
            .margin(Margin::symmetric(12, 9))
            .hint_text(hint),
    );
}
fn add_rule(items: &mut String, rule: &str) {
    if !items.lines().any(|r| r == rule) {
        if !items.is_empty() && !items.ends_with('\n') {
            items.push('\n')
        }
        items.push_str(rule);
    }
}
fn same_app(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}
fn toggle_app(items: &mut String, name: &str, on: bool) {
    let mut list = items
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !same_app(s, name))
        .collect::<Vec<_>>();
    if on {
        list.push(name);
    }
    *items = list.join("\n");
}
#[cfg(windows)]
fn show_folder(path: &std::path::Path) {
    if let Some(root) = std::env::var_os("SystemRoot") {
        let _ = std::process::Command::new(PathBuf::from(root).join("explorer.exe"))
            .arg(path)
            .spawn();
    }
}
#[cfg(not(windows))]
fn show_folder(path: &std::path::Path) {
    let path = path.to_owned();
    std::thread::spawn(move || {
        let _ = std::process::Command::new("xdg-open").arg(path).status();
    });
}
#[cfg(not(windows))]
fn running_apps() -> Vec<String> {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().parse::<u32>().is_ok())
        .filter_map(|e| std::fs::read_link(e.path().join("exe")).ok())
        .filter_map(|p| Some(p.file_name()?.to_str()?.to_owned()))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}
#[cfg(windows)]
fn running_apps() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    let Some(root) = std::env::var_os("SystemRoot") else {
        return vec![];
    };
    let Ok(data) = std::process::Command::new(PathBuf::from(root).join("System32/tasklist.exe"))
        .creation_flags(0x08000000)
        .args(["/fo", "csv", "/nh"])
        .output()
    else {
        return vec![];
    };
    String::from_utf8_lossy(&data.stdout)
        .lines()
        .filter_map(|s| s.strip_prefix('"')?.split('"').next())
        .filter(|s| s.to_lowercase().ends_with(".exe"))
        .map(str::to_owned)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        #[cfg(target_os = "linux")]
        if let Some(link) = &mut self.link {
            link.poll(&mut self.cfg, &mut self.active_port, self.settings);
        }
        let s = self.shared.lock().unwrap().clone();
        if !self.preview {
            self.maintenance.poll(
                ctx,
                &self.cfg,
                s.phase == Phase::Online,
                matches!(s.phase, Phase::Idle | Phase::Error),
                self.active_port,
            );
        }
        let (status, color) = match s.phase {
            Phase::Online if !s.message.is_empty() => ("CHECK FAILED", RED),
            Phase::Connecting => ("CONNECTING", GOLD),
            Phase::Online => ("CONNECTED", MINT),
            Phase::Error => ("FAILED", RED),
            Phase::Blocked => ("BLOCKED", RED),
            Phase::Stopping => ("STOPPING", GOLD),
            Phase::Idle => ("OFFLINE", MUTED),
        };
        #[cfg(windows)]
        if let Some(tray) = &mut self.tray {
            if tray.tick(status) {
                let _ = self.tx.send(Command::Stop);
                ctx.request_repaint_after(Duration::from_millis(300));
            }
        }
        CentralPanel::default()
            .frame(Frame::NONE.fill(BG))
            .show(ctx, |ui| {
                let p = ui.painter().clone();
                let w = ui.max_rect().width();
                let h = ui.max_rect().height();
                mark(&p, pos2(45., 36.), 1.);
                label(&p, 72., 36., "DeltaTorX", 22., WHITE);
                label(&p, 183., 37., &format!("v{VERSION}"), 12., MUTED);
                line(&p, pos2(30., 72.), pos2(w - 30., 72.), 1., BORDER);
                p.circle_filled(pos2(w - 256., 36.), 4., color);
                label(&p, w - 243., 36., status, 12., color);
                if self.map.open {
                    self.map.show(ui, w, h, &s, &self.tx, self.preview)
                } else if self.settings {
                    self.preferences(ui, w, h, &s);
                } else {
                    if button(
                        ui,
                        rect(243., 18., 104., 36.),
                        "map",
                        "Circuit map",
                        true,
                        false,
                    ) {
                        self.map.open = true;
                        ctx.request_repaint();
                    }
                    if let Some(v) = &self.maintenance.update {
                        let title = format!("Update {}", v.tag);
                        if button(
                            ui,
                            rect(w - 418., 18., 132., 36.),
                            "update",
                            &title,
                            true,
                            true,
                        ) {
                            self.edit();
                            self.page = 6;
                        }
                    }
                    if button(
                        ui,
                        rect(w - 135., 18., 105., 36.),
                        "settings",
                        "Settings",
                        true,
                        false,
                    ) {
                        self.edit();
                    }
                    self.home(ui, w, h, &s);
                }
            });
        if !self.settings || self.page != 7 {
            self.directory.stop();
        }
        if let Some(start) = self.idle_test {
            if start.elapsed() >= Duration::from_secs(8) {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(Duration::from_secs(8).saturating_sub(start.elapsed()));
            }
        }
        if self.preview {
            self.frame += 1;
            if matches!(self.frame, 4 | 10 | 16 | 22) {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            }
            if let Some(img) = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            }) {
                let bytes = img
                    .pixels
                    .iter()
                    .flat_map(|c| c.to_array())
                    .collect::<Vec<_>>();
                let output = if self.map.open {
                    "circuit.png"
                } else if self.settings && self.page == 7 {
                    "vpn-gate.png"
                } else if self.settings {
                    "preferences.png"
                } else {
                    "window.png"
                };
                image::save_buffer(
                    output,
                    &bytes,
                    img.size[0] as u32,
                    img.size[1] as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                if self.map.open {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                } else if self.settings && self.page == 0 {
                    self.page = 7;
                    self.frame = 12;
                    self.directory.preview(&mut self.draft);
                } else if self.settings {
                    self.settings = false;
                    self.frame = 18;
                    self.map.open = true;
                    // Isolated UI preview only. Never populate a real session with sample relays.
                    use deltatorx_core::{Circuit, Hop};
                    let mut state = self.shared.lock().unwrap();
                    state.circuits = Arc::new(vec![Circuit {
                        number: 42,
                        streams: 2,
                        hops: [
                            ("US", "Sample entry", "192.0.2.3"),
                            ("NL", "Sample middle", "198.51.100.8"),
                            ("JP", "Sample exit", "203.0.113.4"),
                        ]
                        .into_iter()
                        .map(|(code, name, ip)| Hop {
                            name: name.into(),
                            id: String::new(),
                            country: Some(code.into()),
                            ip: ip.parse().ok(),
                        })
                        .collect(),
                    }]);
                    state.phase = Phase::Online;
                } else {
                    self.edit();
                    self.page = 0;
                    self.frame = 6;
                }
            }
            ctx.request_repaint();
        } else {
            // The window sleeps between events when offline.
            let delay = match s.phase {
                // The visible home ring requests its own frames. Other pages
                // only need occasional connection status updates.
                Phase::Connecting => Some(250),
                Phase::Stopping => Some(180),
                Phase::Blocked => Some(1000),
                Phase::Online => Some(if s.measuring || s.pinging {
                    200
                } else if self.cfg.economy {
                    3000
                } else {
                    1000
                }),
                _ => None,
            };
            if let Some(ms) = delay {
                let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
                ctx.request_repaint_after(Duration::from_millis(if minimized { 5000 } else { ms }));
            }
            if ctx.input(|i| {
                i.pointer.any_released() || i.key_released(Key::Enter) || i.key_released(Key::Space)
            }) {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }
    }
}

#[test]
fn connecting_ring_requests_frames_only_while_visible() {
    use eframe::App as _;
    let ctx = Context::default();
    let (tx, _) = std::sync::mpsc::channel();
    let settings = Profile {
        updates: false,
        bridge_updates: false,
        ..Default::default()
    };
    let mut app = App::new(
        &eframe::CreationContext::_new_kittest(ctx.clone()),
        settings,
        std::env::temp_dir().join("DeltaTorX animation test/settings.json"),
        tx,
        Default::default(),
        false,
        true,
    );
    app.shared.lock().unwrap().phase = Phase::Connecting;
    for economy in [true, false] {
        app.cfg.economy = economy;
        for minimized in [false, true] {
            let mut delay = Duration::MAX;
            for _ in 0..5 {
                let mut input = RawInput {
                    screen_rect: Some(rect(0., 0., 850., 614.)),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&ViewportId::ROOT)
                    .unwrap()
                    .minimized = Some(minimized);
                let frame = ctx.run(input, |ctx| {
                    app.update(ctx, &mut eframe::Frame::_new_kittest())
                });
                delay = frame.viewport_output[&ViewportId::ROOT].repaint_delay;
            }
            assert_eq!(delay.is_zero(), !minimized);
        }
    }
}
