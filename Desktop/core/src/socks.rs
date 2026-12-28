use crate::invalid;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

/// Time a real CONNECT through Tor, optionally continuing through the chained proxy.
/// Target DNS never uses the PC's resolver. A listening local socket is not a successful ping.
pub fn ping(port: u16, relay: Option<(&str, u16)>) -> io::Result<u64> {
    let start = Instant::now();
    let mut pipe = local_proxy(port, Duration::from_secs(6))?;
    if let Some((host, port)) = relay {
        connect(&mut pipe, host, port)?;
    }
    connect(&mut pipe, "1.1.1.1", 443)?;
    Ok(start.elapsed().as_millis() as u64)
}

fn local_proxy(port: u16, read_timeout: Duration) -> io::Result<TcpStream> {
    let local = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let pipe = TcpStream::connect_timeout(&local, Duration::from_secs(2))?;
    pipe.set_read_timeout(Some(read_timeout))?;
    pipe.set_write_timeout(Some(Duration::from_secs(3)))?;
    Ok(pipe)
}

pub(crate) fn connect_via_proxy(proxy: u16, host: &str, port: u16) -> io::Result<()> {
    connect(&mut local_proxy(proxy, Duration::from_secs(8))?, host, port)
}

fn connect(stream: &mut (impl Read + Write), host: &str, port: u16) -> io::Result<()> {
    stream.write_all(&[5, 1, 0])?;
    let mut hello = [0; 2];
    stream.read_exact(&mut hello)?;
    if hello != [5, 0] {
        return Err(invalid("SOCKS5 authentication rejected."));
    }
    let mut request = vec![5, 1, 0];
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        request.push(1);
        request.extend_from_slice(&ip.octets());
    } else {
        request.push(3);
        request.push(
            host.len()
                .try_into()
                .map_err(|_| invalid("Relay hostname too long."))?,
        );
        request.extend_from_slice(host.as_bytes());
    }
    request.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&request)?;
    let mut response = [0; 4];
    stream.read_exact(&mut response)?;
    if response[..3] != [5, 0, 0] {
        return Err(invalid(format!(
            "SOCKS5 CONNECT rejected ({}).",
            response[1]
        )));
    }
    let size = match response[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut len = [0];
            stream.read_exact(&mut len)?;
            if len[0] == 0 {
                return Err(invalid("Empty SOCKS5 reply hostname."));
            }
            len[0] as usize
        }
        _ => return Err(invalid("Malformed SOCKS5 reply.")),
    };
    stream.read_exact(&mut [0; 257][..size + 2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::TcpListener, thread};
    fn probe(reply: &'static [u8], two: bool) -> io::Result<u64> {
        let proxy = TcpListener::bind("127.0.0.1:0")?;
        let port = proxy.local_addr()?.port();
        let server = thread::spawn(move || {
            let (mut client, _) = proxy.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            for chain in [true, false] {
                if chain && !two {
                    continue;
                }
                let mut hello = [0; 3];
                client.read_exact(&mut hello).unwrap();
                assert_eq!(hello, [5, 1, 0]);
                client.write_all(&[5, 0]).unwrap();
                let mut request = vec![0; if chain { 12 } else { 10 }];
                client.read_exact(&mut request).unwrap();
                if chain {
                    assert_eq!(request, b"\x05\x01\x00\x03\x05relay\x04\x38");
                } else {
                    assert_eq!(request, [5, 1, 0, 1, 1, 1, 1, 1, 1, 187]);
                }
                client.write_all(reply).unwrap();
            }
        });
        let result = ping(port, two.then_some(("relay", 1080)));
        server.join().unwrap();
        result
    }
    #[test]
    fn connects_through_one_or_two_hops() {
        probe(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0], false).unwrap();
        probe(&[5, 0, 0, 3, 1, b'x', 0, 0], true).unwrap();
    }
    #[test]
    fn rejected_truncated_and_empty_replies_are_not_latency() {
        assert!(probe(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0], false).is_err());
        assert!(probe(&[5, 0, 0, 1, 0, 0, 0, 0], false).is_err());
        assert!(probe(&[5, 0, 0, 3, 0, 0, 0], false).is_err());
    }
}
