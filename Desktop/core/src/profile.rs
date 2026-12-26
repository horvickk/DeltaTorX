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
}

impl Transport {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Direct => "Direct",
            Self::Obfs4 => "obfs4",
            Self::Snowflake => "Snowflake",
            Self::WebTunnel => "WebTunnel",
            Self::Custom => "Custom bridge",
        }
    }

    pub fn candidates(self) -> Vec<Self> {
        match self {
            Self::Auto => vec![Self::Direct, Self::Obfs4, Self::Snowflake],
            explicit => vec![explicit],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub mode: Mode,
    pub transport: Transport,
    pub port: u16,
    pub exit: String,
    pub custom_bridge: String,
    pub chain: String,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            mode: Mode::System,
            transport: Transport::Auto,
            port: 9050,
            exit: String::new(),
            custom_bridge: String::new(),
            chain: String::new(),
        }
    }
}

impl Profile {
    pub fn validate(&self) -> io::Result<()> {
        if self.port < 1024 {
            return Err(invalid("Choose a local port from 1024 to 65535."));
        }
        if !self.exit.is_empty()
            && (self.exit.len() != 2 || !self.exit.bytes().all(|b| b.is_ascii_alphabetic()))
        {
            return Err(invalid(
                "Use a two-letter exit country code or leave it empty.",
            ));
        }
        if self.transport == Transport::Custom {
            bridge_line(&self.custom_bridge)?;
        }
        self.relay()?;
        Ok(())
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

fn bridge_line(raw: &str) -> io::Result<(&str, &str)> {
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
    if !matches!(kind, "obfs4" | "webtunnel" | "snowflake")
        || !words.next().is_some_and(|x| {
            x.parse::<std::net::SocketAddr>()
                .is_ok_and(|a| a.port() > 0)
        })
    {
        return Err(invalid(
            "Expected an obfs4, webtunnel or snowflake bridge line.",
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
        "ClientOnly 1\nAvoidDiskWrites 1\nSocksPort auto\nControlPort auto\nCookieAuthentication 1\nSafeLogging 1\nLog notice stdout\nGeoIPFile ./data/geoip\nGeoIPv6File ./data/geoip6\n"
    );
    for (name, path) in [
        ("DataDirectory", state.to_owned()),
        ("ControlPortWriteToFile", state.join("control.port")),
        ("CookieAuthFile", state.join("control.cookie")),
    ] {
        data.push_str(&format!("{name} {}\n", quote(&path)));
    }
    if !cfg.exit.is_empty() {
        data.push_str(&format!(
            "ExitNodes {{{}}}\nStrictNodes 0\n",
            cfg.exit.to_ascii_lowercase()
        ));
    }
    let (kind, lines) = match transport {
        Transport::Direct => return Ok(data),
        Transport::Auto => return Err(invalid("Choose a concrete transport.")),
        Transport::Custom => {
            let (kind, line) = bridge_line(&cfg.custom_bridge)?;
            (kind, vec![line])
        }
        other => {
            let kind = match other {
                Transport::Obfs4 => "obfs4",
                Transport::WebTunnel => "webtunnel",
                _ => "snowflake",
            };
            let lines = bridges
                .lines()
                .filter_map(|s| bridge_line(s.trim()).ok())
                .filter_map(|(k, line)| (k == kind).then_some(line))
                .take(8)
                .collect::<Vec<_>>();
            if lines.is_empty() {
                return Err(invalid(format!("No bundled {kind} bridges.")));
            }
            (kind, lines)
        }
    };
    data.push_str(&format!(
        "UseBridges 1\nClientTransportPlugin {kind} exec ./tor/pluggable_transports/lyrebird{}\n",
        std::env::consts::EXE_SUFFIX
    ));
    for line in lines {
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
