use crate::invalid;
use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    time::Duration,
};

pub struct Control(BufReader<TcpStream>);

impl Control {
    pub fn open(dir: &Path) -> io::Result<Self> {
        let file = fs::read_to_string(dir.join("control.port"))?;
        let addr = file
            .lines()
            .find_map(|s| s.strip_prefix("PORT="))
            .and_then(|s| s.parse::<SocketAddr>().ok())
            .filter(|a| a.ip().is_loopback())
            .ok_or_else(|| invalid("Invalid local control address."))?;
        let cookie = fs::read(dir.join("control.cookie"))?;
        if cookie.len() != 32 {
            return Err(invalid("Missing Tor control cookie."));
        }
        let stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500))?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut ctl = Self(BufReader::new(stream));
        let auth = cookie
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        ctl.query(&format!("AUTHENTICATE {auth}"))?;
        ctl.query("TAKEOWNERSHIP")?;
        Ok(ctl)
    }

    pub fn query(&mut self, command: &str) -> io::Result<String> {
        write!(self.0.get_mut(), "{command}\r\n")?;
        let mut reply = String::new();
        loop {
            let mut line = String::new();
            if self.0.read_line(&mut line)? == 0 || !line.starts_with("250") || line.len() < 4 {
                return Err(invalid("The Tor control channel stopped responding."));
            }
            reply.push_str(line[4..].trim_end());
            reply.push('\n');
            if line.as_bytes()[3] == b' ' {
                return Ok(reply);
            }
            if line.as_bytes()[3] == b'+' {
                loop {
                    let mut data = String::new();
                    if self.0.read_line(&mut data)? == 0 || reply.len() > 131072 {
                        return Err(invalid("Invalid Tor data block."));
                    }
                    if data.trim_end() == "." {
                        break;
                    }
                    reply.push_str(&data);
                }
                continue;
            }
            if line.as_bytes()[3] != b'-' || reply.len() > 32768 {
                return Err(invalid("Unexpected Tor reply."));
            }
        }
    }

    pub fn progress(&mut self) -> io::Result<u8> {
        let reply = self.query("GETINFO status/bootstrap-phase")?;
        progress(&reply).ok_or_else(|| invalid("Missing bootstrap percentage."))
    }

    pub fn socks(&mut self) -> io::Result<u16> {
        let reply = self.query("GETINFO net/listeners/socks")?;
        reply
            .split('"')
            .filter_map(|s| s.parse::<SocketAddr>().ok())
            .find(|a| a.ip() == std::net::Ipv4Addr::LOCALHOST)
            .map(|a| a.port())
            .ok_or_else(|| invalid("Tor did not create an IPv4 SOCKS listener."))
    }

    pub fn bytes(&mut self) -> io::Result<(u64, u64)> {
        let lines = self.query("GETINFO traffic/read traffic/written")?;
        let get = |key: &str| {
            lines
                .lines()
                .find_map(|l| l.strip_prefix(key)?.parse::<u64>().ok())
                .unwrap_or_default()
        };
        Ok((get("traffic/read="), get("traffic/written=")))
    }
}

fn progress(s: &str) -> Option<u8> {
    s.split_whitespace()
        .find_map(|w| w.strip_prefix("PROGRESS=")?.parse::<u8>().ok())
        .filter(|n| *n <= 100)
}

#[test]
fn parses_bootstrap() {
    assert_eq!(
        progress("status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS=35 TAG=loading_status"),
        Some(35)
    );
    assert_eq!(progress("PROGRESS=150"), None);
    assert_eq!(progress("SUMMARY=Unknown"), None);
}
