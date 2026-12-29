use crate::invalid;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    System,
    Socks,
    Tunnel,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Transport {
    #[default]
    Auto,
    Direct,
    Obfs4,
    Snowflake,
    WebTunnel,
    Custom,
    Vanilla,
    Meek,
    Dnstt,
    Fresh,
    Combined,
}

impl Transport {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Direct => "Direct",
            Self::Obfs4 => "obfs4",
            Self::Snowflake => "Snowflake",
            Self::WebTunnel => "WebTunnel",
            Self::Custom => "Custom bridges",
            Self::Vanilla => "Vanilla",
            Self::Meek => "Meek Lite",
            Self::Dnstt => "DNSTT",
            Self::Fresh => "Fresh",
            Self::Combined => "Combined",
        }
    }

    pub const RACERS: [Self; 7] = [
        Self::Direct,
        Self::Obfs4,
        Self::WebTunnel,
        Self::Snowflake,
        Self::Vanilla,
        Self::Meek,
        Self::Dnstt,
    ];

    pub fn files(self) -> &'static [&'static str] {
        match self {
            Self::Obfs4 => &["obfs4"],
            Self::Snowflake => &["snowflake"],
            Self::WebTunnel => &["webtunnel", "webtunnel_ipv6"],
            Self::Vanilla => &["vanilla"],
            Self::Meek => &["meek_lite"],
            Self::Fresh => &[
                "obfs4_72h",
                "vanilla_72h",
                "webtunnel_72h",
                "obfs4_ipv6_72h",
                "vanilla_ipv6_72h",
                "webtunnel_ipv6_72h",
            ],
            Self::Combined => &["obfs4", "vanilla", "webtunnel", "webtunnel_ipv6"],
            _ => &[],
        }
    }
}

pub const DEFAULT_TORRC:&str="MaxCircuitDirtiness 600\nNewCircuitPeriod 30\nSocksTimeout 60\nAvoidDiskWrites 1\nConfluxEnabled auto";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Split {
    #[default]
    Off,
    Bypass,
    Only,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub mode: Mode,
    pub transport: Transport,
    pub port: u16,
    pub exit: String,
    pub custom_bridge: String,
    pub chain: String,
    pub gate: String,
    pub kill_switch: bool,
    pub tray: bool,
    pub startup: bool,
    pub racers: Vec<Transport>,
    pub memory: bool,
    pub recovery: bool,
    pub economy: bool,
    pub logging: bool,
    pub updates: bool,
    pub bridge_updates: bool,
    pub template: String,
    pub split: Split,
    pub processes: String,
    pub routes: String,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            mode: if cfg!(target_os = "linux") {
                Mode::Socks
            } else {
                Mode::System
            },
            transport: Transport::Auto,
            port: 9050,
            exit: String::new(),
            custom_bridge: String::new(),
            chain: String::new(),
            gate: String::new(),
            kill_switch: false,
            tray: true,
            startup: false,
            racers: vec![Transport::Direct, Transport::Obfs4, Transport::Snowflake],
            memory: true,
            recovery: true,
            economy: true,
            logging: true,
            updates: true,
            bridge_updates: true,
            template: DEFAULT_TORRC.to_owned(),
            split: Split::Off,
            processes: String::new(),
            routes: String::new(),
        }
    }
}

impl Profile {
    pub fn validate(&self) -> io::Result<()> {
        if self.port < 1024 {
            return Err(invalid("Choose a local port from 1024 to 65535."));
        }
        self.countries()?;
        if self.racers.is_empty()
            || self.racers.len() > Transport::RACERS.len()
            || self
                .racers
                .iter()
                .enumerate()
                .any(|(i, t)| !Transport::RACERS.contains(t) || self.racers[..i].contains(t))
        {
            return Err(invalid("Select at least one Auto transport."));
        }
        if self.transport == Transport::Custom {
            if self.custom_bridge.len() > 65536 || self.custom_bridge.trim().is_empty() {
                return Err(invalid("Enter at least one bridge, up to 64 KB."));
            }
            for line in self.custom_bridge.lines().filter(|l| !l.trim().is_empty()) {
                bridge_line(line)?;
            }
        }
        if self.split != Split::Off && self.processes.trim().is_empty() {
            return Err(invalid(
                "Choose at least one application for split tunneling.",
            ));
        }
        crate::route::processes(self)?;
        let rules = crate::route::rules(self, "tor")?;
        if self.kill_switch
            && self.mode == Mode::Tunnel
            && (self.split != Split::Off || rules.iter().any(|rule| rule["outbound"] == "uplink"))
        {
            return Err(invalid(
                "Kill Switch needs Full tunnel without app exclusions or bypass rules.",
            ));
        }
        if !self.gate.is_empty() {
            crate::gate::endpoint(&self.gate)?;
            if !self.chain.trim().is_empty() {
                return Err(invalid("Choose VPN Gate or a SOCKS5 relay, one at a time."));
            }
        }
        self.directives()?;
        self.relay()?;
        Ok(())
    }

    pub fn candidates(&self, previous: Option<Transport>) -> Vec<Transport> {
        if self.transport != Transport::Auto {
            return vec![self.transport];
        }
        let mut list = self.racers.clone();
        if self.memory {
            if let Some(i) = list.iter().position(|t| Some(*t) == previous) {
                list.swap(0, i)
            }
        }
        list
    }

    pub fn countries(&self) -> io::Result<String> {
        let mut out = Vec::new();
        for code in self
            .exit
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
        {
            if code.len() != 2 || !code.bytes().all(|c| c.is_ascii_alphabetic()) || out.len() >= 32
            {
                return Err(invalid(
                    "Use up to 32 two-letter exit country codes, for example DE, NL.",
                ));
            }
            out.push(format!("{{{}}}", code.to_ascii_lowercase()))
        }
        Ok(out.join(","))
    }

    // Local listeners, control authentication, plugins and file paths are
    // owned by the client. The editable subset can never replace them.
    fn directives(&self) -> io::Result<String> {
        const ALLOWED: &[&str] = &[
            "MaxCircuitDirtiness",
            "NewCircuitPeriod",
            "CircuitBuildTimeout",
            "CircuitStreamTimeout",
            "SocksTimeout",
            "CircuitsAvailableTimeout",
            "LearnCircuitBuildTimeout",
            "ConfluxEnabled",
            "ConfluxClientUX",
            "ConnectionPadding",
            "CircuitPadding",
            "AvoidDiskWrites",
            "UseMicrodescriptors",
            "NumEntryGuards",
            "NumDirectoryGuards",
            "NumPrimaryGuards",
            "KeepalivePeriod",
            "FetchDirInfoEarly",
            "FetchDirInfoExtraEarly",
            "PathsNeededToBuildCircuits",
            "MaxClientCircuitsPending",
            "ClientBootstrapConsensusMaxInProgressTries",
            "DormantOnFirstStartup",
            "DormantCanceledByStartup",
            "CircuitPriorityHalflife",
            "Schedulers",
            "StrictNodes",
            "ClientUseIPv6",
            "ClientPreferIPv6ORPort",
            "ClientPreferIPv6DirPort",
        ];
        if self.template.len() > 8192 {
            return Err(invalid("Tor settings exceed 8 KB."));
        }
        let mut output = String::new();
        for line in self
            .template
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let (key, value) = line
                .split_once(' ')
                .ok_or_else(|| invalid("Use one Tor setting and value per line."))?;
            if !ALLOWED.iter().any(|k| k.eq_ignore_ascii_case(key))
                || value.trim().is_empty()
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" .,_-".contains(&b))
            {
                return Err(invalid(format!(
                    "Unsupported Tor setting: {}",
                    key.chars().take(36).collect::<String>()
                )));
            }
            output.push_str(line);
            output.push('\n')
        }
        Ok(output)
    }

    /// The optional second SOCKS5 hop is contacted through Tor, never resolved locally.
    pub fn relay(&self) -> io::Result<Option<(&str, u16)>> {
        let s = self.chain.trim();
        if s.is_empty() {
            return Ok(None);
        }
        let err = || invalid("Enter a SOCKS5 relay as hostname:port, without credentials.");
        let (host, port) = s.rsplit_once(':').ok_or_else(err)?;
        let port = port.parse::<u16>().map_err(|_| err())?;
        if port == 0
            || host.len() > 253
            || host.split('.').any(|part| {
                part.is_empty()
                    || part.len() > 63
                    || part.starts_with('-')
                    || part.ends_with('-')
                    || !part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
        {
            return Err(err());
        }
        Ok(Some((host, port)))
    }
}

pub(crate) fn bridge_line(raw: &str) -> io::Result<(&str, &str)> {
    if raw.len() > 4096
        || raw
            .chars()
            .any(|c| c.is_control() || matches!(c, '#' | '\\' | '"'))
    {
        return Err(invalid(
            "Use a single bridge line without control characters.",
        ));
    }
    let raw = raw.trim();
    let line = raw.strip_prefix("Bridge ").unwrap_or(raw).trim();
    let mut words = line.split_whitespace();
    let kind = words.next().unwrap_or_default();
    if kind
        .parse::<std::net::SocketAddr>()
        .is_ok_and(|a| a.port() != 0)
    {
        return Ok(("vanilla", line));
    }
    if !matches!(kind, "obfs4" | "webtunnel" | "snowflake" | "meek_lite")
        || !words.next().is_some_and(|x| {
            x.parse::<std::net::SocketAddr>()
                .is_ok_and(|a| a.port() > 0)
        })
    {
        return Err(invalid(
            "Expected a vanilla, obfs4, webtunnel, meek_lite or snowflake bridge.",
        ));
    }
    Ok((kind, line))
}

fn quote(path: &Path) -> String {
    format!(
        "\"{}\"",
        path.to_string_lossy()
            .replace('\\', "/")
            .replace('"', "\\\"")
    )
}

pub(crate) fn torrc(
    cfg: &Profile,
    transport: Transport,
    state: &Path,
    bridges: &str,
) -> io::Result<String> {
    cfg.validate()?;
    // Keep the process working directory at the bundled engines. Tor splits
    // transport arguments on spaces. Use a constant relative program path,
    // even for installations under e.g. C:\Program Files.
    let mut data = String::from(
        "ClientOnly 1\nSocksPort auto\nControlPort auto\nCookieAuthentication 1\nSafeLogging 1\nLog notice stdout\nGeoIPFile ./data/geoip\nGeoIPv6File ./data/geoip6\n"
    );
    for (name, path) in [
        ("DataDirectory", state.to_owned()),
        ("ControlPortWriteToFile", state.join("control.port")),
        ("CookieAuthFile", state.join("control.cookie")),
    ] {
        data.push_str(&format!("{name} {}\n", quote(&path)));
    }
    let countries = cfg.countries()?;
    if !countries.is_empty() {
        data.push_str(&format!("ExitNodes {countries}\n"))
    }
    data.push_str(&cfg.directives()?);
    let kind = match transport {
        Transport::Direct => return Ok(data),
        Transport::Auto => return Err(invalid("Choose a concrete transport.")),
        Transport::Custom | Transport::Fresh | Transport::Combined => "",
        Transport::WebTunnel => "webtunnel",
        Transport::Obfs4 => "obfs4",
        Transport::Snowflake => "snowflake",
        Transport::Vanilla | Transport::Dnstt => "vanilla",
        Transport::Meek => "meek_lite",
    };
    let source = if transport == Transport::Custom {
        cfg.custom_bridge.as_str()
    } else {
        bridges
    };
    let mut plugins = std::collections::BTreeSet::new();
    let mut entries = Vec::new();
    for (k, line) in source.lines().filter_map(|l| bridge_line(l.trim()).ok()) {
        if !kind.is_empty() && k != kind {
            continue;
        }
        if k != "vanilla" {
            plugins.insert(k);
        }
        if !entries.contains(&line) {
            entries.push(line)
        }
        if transport != Transport::Custom && entries.len() >= 20 {
            break;
        }
    }
    if entries.is_empty() {
        return Err(invalid(format!("No usable {} bridges.", transport.label())));
    }
    data.push_str("UseBridges 1\n");
    if !plugins.is_empty() {
        let names = plugins.into_iter().collect::<Vec<_>>().join(",");
        data.push_str(&format!(
            "ClientTransportPlugin {names} exec ./tor/pluggable_transports/lyrebird{}\n",
            std::env::consts::EXE_SUFFIX
        ));
    }
    for line in entries {
        data.push_str(&format!("Bridge {line}\n"));
    }

    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_config_injection() {
        let mut cfg = Profile {
            transport: Transport::Custom,
            ..Default::default()
        };
        for s in [
            "obfs4 1.2.3.4:443\nSocksPort 0.0.0.0:80",
            "unknown 10.1.1.1:20",
            "webtunnel 1.2.3.4:1\\",
            "",
        ] {
            cfg.custom_bridge = s.into();
            assert!(cfg.validate().is_err());
        }
        cfg.custom_bridge = "Bridge obfs4 192.0.2.1:443 cert=test iat-mode=0".into();
        cfg.exit = "DE".into();
        let data = torrc(&cfg, Transport::Custom, Path::new("My App"), "").unwrap();
        assert!(data.contains("ExitNodes {de}"));
        assert!(data.contains("DataDirectory \"My App\""));
        assert!(data.contains("exec ./tor/pluggable_transports/lyrebird"));
        assert!(data.contains("Bridge obfs4 192.0.2.1:443"));
        assert!(!data.contains("Bridge Bridge "));
        cfg.exit = "de\nLog".into();
        assert!(cfg.validate().is_err());
    }
    #[test]
    fn portable_preferences_preserve_old_profiles() {
        let mut cfg: Profile =
            serde_json::from_str(r#"{"transport":"Auto","exit":"DE","port":9090}"#).unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.exit, "DE");
        assert_eq!(cfg.port, 9090);
        assert!(cfg.memory && cfg.economy && cfg.updates);
        cfg.exit = "DE, nl".into();
        assert_eq!(cfg.countries().unwrap(), "{de},{nl}");
        assert_eq!(
            cfg.candidates(Some(Transport::Snowflake))[0],
            Transport::Snowflake
        );
        cfg.template = "ControlPort 0.0.0.0:9000".into();
        assert!(cfg.validate().is_err());
        cfg.template.clear();
        cfg.racers.clear();
        assert!(cfg.validate().is_err());
    }
    #[test]
    fn checks_chain_and_port() {
        let mut cfg = Profile::default();
        for bad in [
            "relay:0",
            "a:b:9",
            "http://server:80",
            "x@y:12",
            "a..b:8",
            "test:65536",
        ] {
            cfg.chain = bad.to_owned();
            assert!(cfg.validate().is_err());
        }
        cfg.chain = "relay.example:1080".into();
        assert_eq!(cfg.relay().unwrap(), Some(("relay.example", 1080)));
        cfg.port = 0;
        assert!(cfg.validate().is_err());
    }
    #[test]
    fn uses_only_matching_bridges() {
        let lines = "snowflake 192.0.2.1:80\nobfs4 192.0.2.2:443\nControlPort 0";
        let text = torrc(
            &Profile::default(),
            Transport::Obfs4,
            Path::new("engine"),
            lines,
        )
        .unwrap();
        assert!(text.contains("Bridge obfs4"));
        assert!(!text.contains("snowflake") && !text.contains("ControlPort 0"));
        assert!(torrc(
            &Profile::default(),
            Transport::WebTunnel,
            Path::new("."),
            lines
        )
        .is_err());
    }
}

#[test]
fn protection_and_proxy_constraints() {
    let mut p: Profile = serde_json::from_str(r#"{"mode":"Tunnel","port":9051}"#).unwrap();
    assert!(!p.kill_switch && !p.startup && p.tray && p.gate.is_empty());
    p.kill_switch = true;
    p.routes = "bypass domain:example.org".into();
    assert!(p.validate().is_err());
    p.routes.clear();
    p.split = Split::Only;
    p.processes = "example.exe".into();
    assert!(p.validate().is_err());
    p.split = Split::Off;
    p.gate = "vpn.opengw.net:443".into();
    assert!(p.validate().is_ok());
    p.chain = "proxy.test:1080".into();
    assert!(p.validate().is_err());
}
