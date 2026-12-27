//! VPN Gate directory entries are untrusted. Only one label beneath opengw.net
//! is allowed. No addresses, options or login data are taken from the CSV.
use std::{
    collections::HashSet,
    io,
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub endpoint: String,
    pub country: String,
    pub name: String,
}

pub fn endpoint(value: &str) -> io::Result<(&str, u16)> {
    let bad = || crate::invalid("Select a valid VPN Gate SSTP server.");
    let (host, p) = value.split_once(':').ok_or_else(bad)?;
    let label = host.strip_suffix(".opengw.net").ok_or_else(bad)?;
    if !(1..=63).contains(&label.len())
        || label.starts_with('-')
        || label.ends_with('-')
        || !label
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        || !p.bytes().all(|c| c.is_ascii_digit())
    {
        return Err(bad());
    }
    let port = p.parse::<u16>().ok().filter(|n| *n > 0).ok_or_else(bad)?;
    Ok((host, port))
}

/// TCP setup time to the advertised SSTP port, including name resolution.
/// A connected client delegates the hostname to its local SOCKS route. A
/// failed proxy request must never cause a direct DNS lookup or connection.
pub fn latency(server: &Server, proxy: Option<u16>) -> io::Result<u64> {
    let (host, port) = endpoint(&server.endpoint)?;
    let start = Instant::now();
    if let Some(proxy) = proxy {
        crate::socks::connect_via_proxy(proxy, host, port)?;
    } else {
        let timeout = Duration::from_secs(4);
        let connected = (host, port).to_socket_addrs()?.any(|addr| {
            let left = timeout.saturating_sub(start.elapsed());
            !left.is_zero() && TcpStream::connect_timeout(&addr, left).is_ok()
        });
        if !connected {
            return Err(io::Error::other("VPN Gate server unreachable."));
        }
    }
    Ok((start.elapsed().as_millis() as u64).max(1))
}

pub fn parse(input: &str, csv: bool) -> Vec<Server> {
    let mut list = Vec::new();
    let mut seen = HashSet::new();
    let mut country = String::new();
    let mut name = String::new();
    let mut header = false;
    let valid = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic());
    for line in input
        .lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
    {
        let raw = if csv {
            if !header {
                header =
                    line.starts_with("#HostName,IP,Score,Ping,Speed,CountryLong,CountryShort,");
                continue;
            }
            if line == "*" {
                break;
            }
            let f = line.splitn(8, ',').collect::<Vec<_>>();
            if f.len() != 8 || !valid(f[6].trim()) {
                continue;
            }
            country = f[6].trim().to_ascii_uppercase();
            name = f[5].trim().to_string();
            format!(
                "{}.opengw.net:443",
                f[0].trim()
                    .to_ascii_lowercase()
                    .trim_end_matches(".opengw.net")
            )
        } else {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.starts_with("===") {
                name.clear();
                country.clear();
                if let Some((a, b)) = line.trim_matches('=').trim().rsplit_once('(') {
                    let code = b.split(')').next().unwrap_or("");
                    if valid(code) {
                        name = a.trim().into();
                        country = code.to_ascii_uppercase();
                    }
                }
                continue;
            }
            let mut s = line.to_ascii_lowercase();
            if !s.contains(':') {
                s.push_str(":443")
            }
            s
        };
        let Ok((host, p)) = endpoint(&raw) else {
            continue;
        };
        let address = format!("{host}:{p}");
        if !seen.insert(address.clone()) {
            continue;
        }
        list.push(Server {
            endpoint: address,
            country: country.clone(),
            name: name.chars().filter(|c| !c.is_control()).take(48).collect(),
        });
        if list.len() == 500 {
            break;
        }
    }
    list
}
#[test]
fn rejects_malformed_and_duplicate_servers() {
    let sample="=== Japan (jp) ===\nVPN-a.opengw.net:443 # safe\nvpn-a.opengw.net\nb.opengw.net:5555\nbad.example.org:443\nfoo.opengw.net:0\nx.y.opengw.net";
    let entries = parse(sample, false);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].country, "JP");
    assert_eq!(entries[1].endpoint, "b.opengw.net:5555");
    let csv="*vpn_servers\n#HostName,IP,Score,Ping,Speed,CountryLong,CountryShort,more\nabc,127.0.0.1,1,1,100,Japan,JP,x\n*";
    assert_eq!(parse(csv, true)[0].endpoint, "abc.opengw.net:443");
    for untrusted in [
        "<html>",
        "bad..opengw.net:443",
        "abc.opengw.net.evil:443",
        "a.opengw.net:443\n--fake",
        "--exec.opengw.net:443",
        "127.0.0.1:443",
    ] {
        assert!(endpoint(untrusted).is_err())
    }
}

#[test]
fn pings_use_the_selected_hostname_and_port_via_socks() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let server = parse("sample.opengw.net:5555", false).pop().unwrap();
    for reply in [0, 5] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let proxy = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut hello = [0; 3];
            stream.read_exact(&mut hello).unwrap();
            assert_eq!(hello, [5, 1, 0]);
            stream.write_all(&[5, 0]).unwrap();
            let expected = b"\x05\x01\x00\x03\x11sample.opengw.net\x15\xb3";
            let mut request = [0; 24];
            stream.read_exact(&mut request).unwrap();
            assert_eq!(&request, expected);
            stream
                .write_all(&[5, reply, 0, 1, 0, 0, 0, 0, 0, 0])
                .unwrap();
        });
        assert_eq!(latency(&server, Some(port)).is_ok(), reply == 0);
        proxy.join().unwrap();
    }
}
