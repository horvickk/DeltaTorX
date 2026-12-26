use crate::{Command, Profile, Snapshot, VERSION};
use deltatorx_core::{Mode, Phase, Transport};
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

pub struct App {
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
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        settings: Profile,
        file: PathBuf,
        tx: Sender<Command>,
        shared: Arc<Mutex<Snapshot>>,
        preview: bool,
    ) -> Self {
        let mut visuals = Visuals::dark();
        visuals.override_text_color = Some(WHITE);
        visuals.selection.bg_fill = C::from_rgb(83, 68, 156);
        visuals.extreme_bg_color = C::from_rgb(9, 12, 22);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        cc.egui_ctx.set_theme(Theme::Dark);
        cc.egui_ctx.set_visuals(visuals);
        Self {
            cfg: settings.clone(),
            draft: settings.clone(),
            port: settings.port.to_string(),
            settings: false,
            file,
            tx,
            shared,
            error: String::new(),
            copied: None,
            preview,
            frame: 0,
        }
    }

    fn save(&mut self, cfg: Profile) -> bool {
        let tmp = self.file.with_extension("tmp");
        let store = || -> std::io::Result<()> {
            cfg.validate()?;
            std::fs::write(&tmp, serde_json::to_vec_pretty(&cfg)?)?;
            std::fs::rename(tmp, &self.file)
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

    fn edit(&mut self) {
        self.draft = self.cfg.clone();
        self.port = self.cfg.port.to_string();
        self.error.clear();
        self.settings = true;
    }

    fn home(&mut self, ui: &mut Ui, w: f32, h: f32, s: &Snapshot) {
        let p = ui.painter().clone();
        let online = s.phase == Phase::Online;
        let pending = s.phase == Phase::Connecting;
        let idle = matches!(s.phase, Phase::Idle | Phase::Error);
        let accent = match s.phase {
            Phase::Online => MINT,
            Phase::Connecting | Phase::Stopping => GOLD,
            Phase::Error => RED,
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
                "Apps that use Windows proxy settings",
            ),
            (
                Mode::Tunnel,
                "Full tunnel",
                "Route TCP and DNS · Requires admin",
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
        if !self.cfg.exit.is_empty() {
            transport += &format!("   ·   {}", self.cfg.exit.to_uppercase());
        }
        if !self.cfg.chain.is_empty() {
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
        for i in (0..15).rev() {
            p.circle_filled(center, 86. + i as f32 * 3.3, glow.gamma_multiply(0.0105));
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
            let t = ui.input(|i| i.time) as f32;
            arc(&p, center, 89., t * 3., 1.4, 4., accent);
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
            Phase::Connecting => "Cancel",
            Phase::Stopping => "Disconnecting",
            Phase::Online => "Disconnect",
        };
        mid(&p, x, cy + 151., action, 28., WHITE);
        let subtitle = if online {
            format!(
                "{}   ·   {}",
                s.transport.unwrap_or_default().label(),
                elapsed(s.started)
            )
        } else if pending {
            s.candidates
                .iter()
                .map(|(t, n)| format!("{} {n}%", t.label()))
                .collect::<Vec<_>>()
                .join("   ·   ")
        } else if s.phase == Phase::Stopping {
            "Restoring network settings".into()
        } else if self.cfg.transport == Transport::Auto {
            "Direct   ·   obfs4   ·   Snowflake".into()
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
                    let _ = self.tx.send(Command::Start(self.cfg.clone()));
                }
            } else if pending || online {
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
        let latency = if s.measuring {
            "Testing…".to_string()
        } else if let Some(ms) = s.ping_ms {
            format!("{ms} ms")
        } else if online {
            "N/A".into()
        } else {
            "—".into()
        };
        let local = format!("127.0.0.1:{}", self.cfg.port);
        for (i, (name, value)) in [
            ("DOWNLOADED", bytes(s.read)),
            ("UPLOADED", bytes(s.written)),
            ("PING", latency),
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
        if button(ui, ping, "ping", "Test", online && !s.measuring, false) {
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

    fn preferences(&mut self, ui: &mut Ui, w: f32, h: f32) {
        let p = ui.painter().clone();
        let col = (w - 84.) / 2.;
        let left = 32.;
        let right = w - 32. - col;
        label(&p, left, 110., "Connection settings", 26., WHITE);
        label(&p, left, 157., "TOR TRANSPORT", 12., MUTED);
        for (i, t) in [
            Transport::Auto,
            Transport::Direct,
            Transport::Snowflake,
            Transport::Obfs4,
            Transport::WebTunnel,
            Transport::Custom,
        ]
        .into_iter()
        .enumerate()
        {
            let width = (col - 10.) / 2.;
            let r = rect(
                left + (i % 2) as f32 * (width + 10.),
                177. + (i / 2) as f32 * 54.,
                width,
                44.,
            );
            if button(ui, r, t.label(), t.label(), true, self.draft.transport == t) {
                self.draft.transport = t;
            }
        }
        let info=match self.draft.transport {
            Transport::Auto=>"Try Direct, obfs4 and Snowflake in parallel. Use the first working connection and close the rest.",
            Transport::Direct=>"Connect to Tor without using a bridge.",
            Transport::Snowflake=>"Use the bundled Snowflake bridges.",
            Transport::Obfs4=>"Use the bundled obfs4 bridges.",
            Transport::WebTunnel=>"Use the bundled WebTunnel bridges.",
            Transport::Custom=>"Paste bridge lines. They are stored locally in settings.json.",
            _=>"Choose a bridge list.",
        };
        let galley = p.layout(info.into(), FontId::proportional(14.), MUTED, col - 10.);
        p.galley(pos2(left, 350.), galley, MUTED);
        if self.draft.transport == Transport::Custom {
            field(
                ui,
                rect(left, 408., col, 37.),
                &mut self.draft.custom_bridge,
                "Bridge obfs4 …",
            );
        }
        label(&p, right, 157., "LOCAL PORT", 12., MUTED);
        label(&p, right + col / 2. + 5., 157., "EXIT COUNTRY", 12., MUTED);
        field(
            ui,
            rect(right, 177., col / 2. - 5., 44.),
            &mut self.port,
            "9050",
        );
        field(
            ui,
            rect(right + col / 2. + 5., 177., col / 2. - 5., 44.),
            &mut self.draft.exit,
            "Auto",
        );
        label(
            &p,
            right,
            241.,
            "Use a two-letter code such as DE, or leave empty.",
            13.,
            MUTED,
        );
        label(&p, right, 286., "PROXY CHAIN   /   OPTIONAL", 12., MUTED);
        field(
            ui,
            rect(right, 304., col, 44.),
            &mut self.draft.chain,
            "SOCKS5 host:port",
        );
        let galley=p.layout("Adds a SOCKS5 relay after Tor. Use a server you trust that accepts connections without a password.".into(),FontId::proportional(14.),MUTED,col-8.);
        p.galley(pos2(right, 361.), galley, MUTED);
        if !self.error.is_empty() {
            let galley = p.layout(self.error.clone(), FontId::proportional(14.), RED, w - 64.);
            p.galley(pos2(left, h - 121.), galley, RED);
        }
        line(&p, pos2(left, h - 89.), pos2(w - 32., h - 89.), 1., BORDER);
        if button(
            ui,
            rect(left, h - 67., 144., 40.),
            "defaults",
            "Reset defaults",
            true,
            false,
        ) {
            self.draft = Profile::default();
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
            if self.save(self.draft.clone()) {
                self.settings = false;
            }
        }
    }
}

fn field(ui: &mut Ui, area: Rect, s: &mut String, hint: &str) {
    panel(ui.painter(), area, 9, CARD, BORDER);
    ui.put(
        area,
        TextEdit::singleline(s)
            .frame(false)
            .text_color(WHITE)
            .font(FontId::proportional(16.))
            .margin(Margin::symmetric(10, 9))
            .hint_text(RichText::new(hint).color(MUTED))
            .char_limit(4096),
    );
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        let s = self.shared.lock().unwrap().clone();
        let (status, color) = match s.phase {
            Phase::Connecting => ("CONNECTING", GOLD),
            Phase::Online => ("CONNECTED", MINT),
            Phase::Error => ("FAILED", RED),
            Phase::Stopping => ("STOPPING", GOLD),
            Phase::Idle => ("OFFLINE", MUTED),
        };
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
                if self.settings {
                    self.preferences(ui, w, h);
                } else {
                    let idle = matches!(s.phase, Phase::Idle | Phase::Error);
                    if button(
                        ui,
                        rect(w - 135., 18., 105., 36.),
                        "settings",
                        "Settings",
                        idle,
                        false,
                    ) {
                        self.edit();
                    }
                    self.home(ui, w, h, &s);
                }
            });
        if self.preview {
            self.frame += 1;
            if self.frame == 4 || self.frame == 10 {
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
                let output = if self.settings {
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
                if self.settings {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                } else {
                    self.edit();
                    self.draft.transport = Transport::Custom;
                    self.frame = 6;
                }
            }
            ctx.request_repaint();
        } else {
            // The window sleeps between events when offline.
            let delay = match s.phase {
                Phase::Connecting => Some(50),
                Phase::Stopping => Some(180),
                Phase::Online => Some(if s.measuring { 160 } else { 1000 }),
                _ => None,
            };
            if let Some(ms) = delay {
                ctx.request_repaint_after(Duration::from_millis(ms));
            }
            if ctx.input(|i| {
                i.pointer.any_released() || i.key_released(Key::Enter) || i.key_released(Key::Space)
            }) {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }
    }
}
