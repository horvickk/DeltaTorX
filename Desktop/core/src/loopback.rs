//! Integration fixture for the actual packaged routing binary. No external
//! destination is contacted. A local SOCKS peer stands in for the Tor circuit.
use crate::invalid;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

fn peer(listener: TcpListener, chain: bool) -> io::Result<()> {
    listener.set_nonblocking(true)?;
    let limit = Instant::now() + Duration::from_secs(8);
    let mut pipe = loop {
        match listener.accept() {
            Ok((s, _)) => break s,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < limit => {
                thread::sleep(Duration::from_millis(25))
            }
            Err(e) => return Err(e),
        }
    };
    pipe.set_nonblocking(false)?;
    pipe.set_read_timeout(Some(Duration::from_secs(5)))?;
    if chain {
        handshake(&mut pipe, b"relay.example\x04\x38")?;
    }
    handshake(&mut pipe, b"probe.invalid\x00\x50")?;
    let mut buf = Vec::new();
    while buf.len() < 8192 && !buf.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        pipe.read_exact(&mut byte)?;
        buf.push(byte[0]);
    }
    if !buf.starts_with(b"GET /check HTTP/1.") {
        return Err(invalid("Unexpected HTTP request."));
    }
    pipe.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\nroute-ok!")
}

fn handshake(pipe: &mut TcpStream, target: &[u8]) -> io::Result<()> {
    let mut hello = [0; 2];
    pipe.read_exact(&mut hello)?;
    let mut methods = vec![0; hello[1] as usize];
    pipe.read_exact(&mut methods)?;
    if hello[0] != 5 || !methods.contains(&0) {
        return Err(invalid("Expected a SOCKS5 handshake."));
    }
    pipe.write_all(&[5, 0])?;
    let mut addr = [0; 5];
    pipe.read_exact(&mut addr)?;
    if addr[..4] != [5, 1, 0, 3] {
        return Err(invalid("Expected a remote DNS request."));
    }
    let mut dst = vec![0; addr[4] as usize + 2];
    pipe.read_exact(&mut dst)?;
    if dst != target {
        return Err(invalid("Unexpected SOCKS5 target."));
    }
    pipe.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
}

pub fn verify(port: u16, listener: TcpListener, chain: bool) -> io::Result<()> {
    let dest = (Ipv4Addr::LOCALHOST, port).into();
    check(dest, listener, chain, "http://probe.invalid/check")
}

pub fn tun(listener: TcpListener) -> io::Result<()> {
    let ip = crate::tunnel::resolve("probe.invalid")?;
    check((ip, 80).into(), listener, false, "/check")?;
    println!("TUN DNS to virtual address to HTTP through SOCKS5 passed.");
    Ok(())
}

fn check(dest: SocketAddr, listener: TcpListener, chain: bool, path: &str) -> io::Result<()> {
    let mock = thread::spawn(move || peer(listener, chain));
    let mut client = TcpStream::connect_timeout(&dest, Duration::from_secs(5))?;
    client.set_read_timeout(Some(Duration::from_secs(8)))?;
    write!(
        client,
        "GET {path} HTTP/1.1\r\nHost: probe.invalid\r\nConnection: close\r\n\r\n"
    )?;
    let mut result = String::new();
    let received = client.take(8192).read_to_string(&mut result);
    mock.join()
        .map_err(|_| io::Error::other("Loopback test stopped."))??;
    received?;
    if !result.contains("route-ok!") {
        return Err(invalid("HTTP proxy did not return the loopback response."));
    }
    println!("HTTP to SOCKS5 round trip and remote hostname forwarding passed (chain={chain}).");
    Ok(())
}
