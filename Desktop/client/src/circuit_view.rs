use super::*;
use deltatorx_core::Circuit;
use std::{collections::BTreeMap, sync::LazyLock};

// A two-degree land grid and approximate country label points derived from
// Natural Earth 1:110m. No tiles, web views or external location lookups.
#[derive(serde::Deserialize)]
struct World {
    centres: BTreeMap<String, [f32; 2]>,
    land: Vec<Vec<u8>>,
}
static WORLD: LazyLock<World> =
    LazyLock::new(|| serde_json::from_str(include_str!("world.json")).unwrap());

#[derive(Default)]
pub(super) struct Map {
    pub open: bool,
    pinned: Option<u32>,
    next: Option<Instant>,
}

fn color(i: usize, count: usize) -> C {
    if i == 0 {
        PURPLE
    } else if i + 1 == count {
        MINT
    } else {
        C::from_rgb(113, 181, 255)
    }
}
fn plot(p: &Painter, r: Rect, route: Option<&Circuit>) {
    panel(p, r, 16, C::from_rgb(15, 20, 33), BORDER);
    let p = p.with_clip_rect(r.shrink(2.));
    let frame = r.shrink2(vec2(19., 11.));
    let project = |x: f32, y: f32| {
        pos2(
            frame.left() + frame.width() * (x + 180.) / 360.,
            frame.top() + frame.height() * (86. - y) / 144.,
        )
    };
    let mut land = Mesh::default();
    let step = frame.width() / 180.;
    for (i, row) in WORLD.land.iter().enumerate() {
        for x in row {
            let at = project(*x as f32 * 2. - 179., 85. - i as f32 * 2.);
            land.add_colored_rect(
                Rect::from_center_size(at, vec2(step * 0.68, frame.height() / 106.)),
                C::from_rgb(53, 66, 92),
            );
        }
    }
    p.add(Shape::mesh(land));
    let Some(c) = route else {
        let r = Rect::from_center_size(r.center(), vec2(318., 54.));
        panel(&p, r, 12, CARD, BORDER);
        mid(
            &p,
            r.center().x,
            r.center().y,
            "No built Tor circuit to display",
            16.,
            MUTED,
        );
        return;
    };
    let mut nodes: Vec<(usize, Pos2, Pos2)> = Vec::new();
    for (i, h) in c.hops.iter().enumerate() {
        let Some([lon, lat]) = h.country.as_ref().and_then(|code| WORLD.centres.get(code)) else {
            continue;
        };
        let at = project(*lon, *lat);
        let mut pin = at;
        // Nearby relays and multiple hops in the same country get separate
        // markers. Thin leaders retain the true country anchor.
        for n in 0..50 {
            if r.shrink(15.).contains(pin)
                && nodes.iter().all(|(_, _, old)| old.distance(pin) > 26.)
            {
                break;
            }
            pin = at + Vec2::angled(n as f32 * 2.4) * (28. + (n / 9) as f32 * 20.);
        }
        nodes.push((i, at, pin));
    }
    for pair in nodes.windows(2) {
        let (index, _, from) = pair[0];
        let (j, _, to) = pair[1];
        if j != index + 1 {
            continue;
        }
        let height = (from.distance(to) * 0.27).clamp(12., 74.);
        let bend = if from.y.min(to.y) < r.top() + height + 8. {
            height
        } else {
            -height
        };
        let point = |t: f32| from + (to - from) * t + vec2(0., bend * 4. * t * (1. - t));
        let points = (0..=50).map(|k| point(k as f32 / 50.)).collect::<Vec<_>>();
        let col = color(j, c.hops.len());
        p.add(Shape::line(
            points.clone(),
            Stroke::new(6.0_f32, col.gamma_multiply(0.13)),
        ));
        p.add(Shape::line(points, Stroke::new(1.7_f32, col)));
        if from.distance(to) > 55. {
            let v = (point(0.56) - point(0.54)).normalized();
            for s in [-1., 1.] {
                line(
                    &p,
                    point(0.55),
                    point(0.55) - v * 6. + v.rot90() * s * 4.,
                    1.8,
                    col,
                );
            }
        }
    }
    for (i, at, pin) in nodes {
        let col = color(i, c.hops.len());
        if at != pin {
            line(&p, at, pin, 1., col);
            p.circle_filled(at, 2.4, col);
        }
        p.circle_filled(pin, 15., col.gamma_multiply(0.16));
        p.circle_filled(pin, 10.5, col);
        mid(&p, pin.x, pin.y, &(i + 1).to_string(), 13., BG)
    }
}
impl Map {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        w: f32,
        h: f32,
        s: &Snapshot,
        tx: &Sender<Command>,
        preview: bool,
    ) {
        if button(
            ui,
            rect(w - 135., 18., 105., 36.),
            "close-map",
            "Back",
            true,
            false,
        ) || ui.input(|i| i.key_pressed(Key::Escape))
        {
            self.open = false;
            self.next = None;
            self.pinned = None;
        }
        if !preview && s.phase == Phase::Online && self.next.is_none_or(|t| Instant::now() >= t) {
            let _ = tx.send(Command::Inspect);
            self.next = Some(Instant::now() + Duration::from_secs(5));
            ui.ctx().request_repaint_after(Duration::from_millis(310));
        }
        let p = ui.painter().clone();
        label(&p, 30., 109., "Tor circuit", 24., WHITE);
        if !s.circuits.iter().any(|c| Some(c.number) == self.pinned) {
            self.pinned = None
        }
        let selected = self
            .pinned
            .and_then(|id| s.circuits.iter().find(|c| c.number == id))
            .or_else(|| s.circuits.first());
        if let Some(c) = selected {
            ui.scope_builder(
                UiBuilder::new().max_rect(rect(w - 283., 91., 250., 38.)),
                |ui| {
                    ui.spacing_mut().interact_size.y = 34.;
                    let title = |v: &Circuit| {
                        format!(
                            "#{}   ·   {}",
                            v.number,
                            if v.streams > 0 {
                                format!("{} active streams", v.streams)
                            } else {
                                "Ready".into()
                            }
                        )
                    };
                    ComboBox::from_id_salt("circuits")
                        .width(250.)
                        .selected_text(title(c))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.pinned, None, "Follow most active");
                            for route in s.circuits.iter() {
                                ui.selectable_value(
                                    &mut self.pinned,
                                    Some(route.number),
                                    title(route),
                                );
                            }
                        });
                },
            );
            label(
                &p,
                167.,
                111.,
                if c.streams == 0 {
                    "BUILT  /  IDLE"
                } else {
                    "LIVE  /  IN USE"
                },
                12.,
                if c.streams > 0 { MINT } else { MUTED },
            );
        }
        let bottom = h - 172.;
        plot(
            &p,
            Rect::from_min_max(pos2(30., 144.), pos2(w - 30., bottom)),
            selected,
        );
        if let Some(c) = selected {
            let area = rect(30., bottom + 14., w - 60., 98.);
            ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
                let count = c.hops.len();
                let width = ((w - 60. - (count - 1) as f32 * 12.) / count as f32).max(170.);
                ScrollArea::horizontal()
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(12., 0.);
                        ui.horizontal(|ui| {
                            for (i, hop) in c.hops.iter().enumerate() {
                                let r = ui.allocate_exact_size(vec2(width, 86.), Sense::hover()).0;
                                let p = ui.painter().clone();
                                panel(&p, r, 12, CARD, BORDER);
                                let role = if i == 0 {
                                    "ENTRY"
                                } else if i + 1 == count {
                                    "EXIT"
                                } else {
                                    "MIDDLE"
                                };
                                let x = r.left() + 14.;
                                let y = r.top();
                                label(
                                    &p,
                                    x,
                                    y + 18.,
                                    &format!(
                                        "0{}    {role}    {}",
                                        i + 1,
                                        hop.country.as_deref().unwrap_or("—")
                                    ),
                                    12.,
                                    color(i, count),
                                );
                                label(&p, x, y + 42., &hop.name, 15., WHITE);
                                let ip = hop.ip.map(|v| v.to_string()).unwrap_or_else(|| {
                                    if hop.id.is_empty() {
                                        "Hidden".into()
                                    } else {
                                        "Unavailable".into()
                                    }
                                });
                                label(&p, x, y + 65., &ip, 13., MUTED);
                            }
                        })
                    });
            });
        }
        let note = if !s.hop.is_empty() {
            format!(
                "After Tor   ·   {}        /        Country positions are approximate.",
                s.hop
            )
        } else if selected.is_none() {
            "Connect and open a site to see its active Tor circuit here.".into()
        } else {
            "Approximate country positions   ·   Source: local Tor   ·   Private bridges stay hidden".into()
        };
        label(&p, 32., h - 32., &note, 13., MUTED);
    }
}
#[test]
fn offline_map_valid() {
    assert!(WORLD.centres.contains_key("NL"));
    assert_eq!(WORLD.land.len(), 72);
    assert!(WORLD.land.iter().flatten().all(|x| *x < 180));
}
