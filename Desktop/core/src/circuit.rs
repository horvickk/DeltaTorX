//! Build a circuit view using only Tor's local control port. Never store
//! stream destinations, query public geolocation services or reveal bridges.
use crate::{control::Control, Transport};
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Hop {
    pub name: String,
    pub ip: Option<IpAddr>,
    pub country: Option<String>,
    pub id: String,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Circuit {
    pub number: u32,
    pub streams: usize,
    pub hops: Vec<Hop>,
}

fn paths(circuits: &str, streams: &str, hide_bridge: bool) -> Vec<Circuit> {
    let mut attached = BTreeMap::new();
    for line in streams.lines() {
        let mut parts = line.split_ascii_whitespace();
        if parts.nth(1) != Some("SUCCEEDED") {
            continue;
        }
        if let Some(id) = parts.next().and_then(|v| v.parse::<u32>().ok()) {
            *attached.entry(id).or_insert(0) += 1;
        }
    }
    let mut result = vec![];
    for line in circuits.lines() {
        let mut parts = line.split_ascii_whitespace();
        let Some(number) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if parts.next() != Some("BUILT") {
            continue;
        }
        let Some(route) = parts.next() else { continue };
        if !parts.any(|p| p == "PURPOSE=GENERAL") {
            continue;
        }
        let nodes = route
            .split(',')
            .map(|node| {
                let entry = node.strip_prefix('$')?;
                let (id, nick) = entry.split_once(['~', '=']).unwrap_or((entry, "Relay"));
                if id.len() != 40
                    || !id.bytes().all(|c| c.is_ascii_hexdigit())
                    || nick.len() > 19
                    || !nick.bytes().all(|b| b.is_ascii_alphanumeric())
                {
                    return None;
                }
                Some(Hop {
                    id: id.into(),
                    name: nick.into(),
                    ip: None,
                    country: None,
                })
            })
            .collect::<Option<Vec<_>>>();
        let Some(mut hops) = nodes else { continue };
        if !(2..=8).contains(&hops.len()) {
            continue;
        }
        if hide_bridge {
            hops[0] = Hop {
                id: String::new(),
                name: "Private bridge".into(),
                ip: None,
                country: None,
            };
        }
        result.push(Circuit {
            number,
            streams: *attached.get(&number).unwrap_or(&0),
            hops,
        });
    }
    result.sort_by_key(|c| std::cmp::Reverse((c.streams, c.number)));
    result.truncate(12);
    result
}

#[derive(Default)]
pub(crate) struct Inspector {
    // Cache only relay data for this session. Stream information is always fresh.
    known: HashMap<String, Hop>,
}
impl Inspector {
    pub fn read(&mut self, ctl: &mut Control, transport: Transport) -> Vec<Circuit> {
        let Ok(circuits) = ctl.query("GETINFO circuit-status") else {
            return vec![];
        };
        let Ok(streams) = ctl.query("GETINFO stream-status") else {
            return vec![];
        };
        let mut paths = paths(&circuits, &streams, transport != Transport::Direct);
        if self.known.len() > 256 {
            self.known.clear()
        }
        for hop in paths.iter_mut().flat_map(|c| &mut c.hops) {
            if hop.id.is_empty() {
                continue;
            }
            if let Some(saved) = self.known.get(&hop.id) {
                *hop = saved.clone();
                continue;
            }
            let Ok(ns) = ctl.query(&format!("GETINFO ns/id/{}", hop.id)) else {
                continue;
            };
            hop.ip = ns
                .lines()
                .find(|l| l.starts_with("r "))
                .and_then(|l| l.split_ascii_whitespace().rev().nth(2)?.parse().ok());
            if let Some(ip) = hop.ip {
                if let Ok(value) = ctl.query(&format!("GETINFO ip-to-country/{ip}")) {
                    hop.country = value
                        .lines()
                        .next()
                        .and_then(|l| l.split_once('='))
                        .map(|(_, code)| code)
                        .filter(|s| s.len() == 2 && s.bytes().all(|c| c.is_ascii_alphabetic()))
                        .map(str::to_ascii_uppercase);
                }
                self.known.insert(hop.id.clone(), hop.clone());
            }
        }
        paths
    }
}

#[test]
fn active_circuit_first_no_destinations_or_bridge_details() {
    let id = "A".repeat(40);
    let path = format!("${id}~ABC,${id}=Middle,${id}~Exit");
    let data=format!("circuit-status=\n7 BUILT {path} PURPOSE=GENERAL\n9 BUILT {path} PURPOSE=GENERAL\n12 BUILT {path} PURPOSE=HS_CLIENT_REND\n13 EXTENDED {path} PURPOSE=GENERAL");
    let streams="stream-status=\n8 SUCCEEDED 7 private.example:443\n9 NEW 9 hidden:80\n10 SUCCEEDED 7 other:80";
    let m = paths(&data, streams, true);
    assert_eq!(m.len(), 2);
    assert_eq!((m[0].number, m[0].streams), (7, 2));
    assert_eq!(m[0].hops[0].id, "");
    assert_eq!(m[0].hops[1].name, "Middle");
    assert!(!format!("{m:?}").contains("private.example"));
    assert_eq!(paths(&data, "", false)[0].hops[0].name, "ABC");
}
