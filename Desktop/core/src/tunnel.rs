//! The TUN listener can be ready even though the browser route is broken.
//! Verify the virtual DNS server and a TCP flow to the returned address.
use crate::invalid;
use std::{
    io,
    net::{Ipv4Addr, UdpSocket},
    time::Duration,
};

pub fn resolve(host: &str) -> io::Result<Ipv4Addr> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.set_read_timeout(Some(Duration::from_secs(2)))?;
    socket.connect("172.28.97.2:53")?;
    let id = socket.local_addr()?.port().to_be_bytes();
    let mut query = vec![id[0], id[1], 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(invalid("Bad probe name."));
        }
        query.push(label.len() as u8);
        query.extend(label.as_bytes());
    }
    query.extend([0, 0, 1, 0, 1]);
    socket.send(&query)?;
    let mut buf = [0; 1500];
    let n = socket.recv(&mut buf)?;
    response(&query, &buf[..n]).ok_or_else(|| invalid("Tunnel DNS returned no mapped address."))
}

fn response(q: &[u8], b: &[u8]) -> Option<Ipv4Addr> {
    if b.len() < q.len()
        || b[..2] != q[..2]
        || b[2] & 0x80 == 0
        || b[3] & 15 != 0
        || b[6..8] == [0, 0]
        || b[12..q.len()] != q[12..]
    {
        return None;
    }
    let mut pos = q.len();
    loop {
        let n = *b.get(pos)?;
        pos += 1;
        if n & 0xc0 == 0xc0 {
            pos += 1;
            break;
        }
        if n == 0 {
            break;
        }
        if n > 63 {
            return None;
        }
        pos += usize::from(n);
    }
    let rr = b.get(pos..pos + 14)?;
    if rr[..4] != [0, 1, 0, 1] || rr[8..10] != [0, 4] || rr[10] != 198 || !matches!(rr[11], 18 | 19)
    {
        return None;
    }
    Some(Ipv4Addr::new(rr[10], rr[11], rr[12], rr[13]))
}

#[test]
fn only_accepts_mapped_dns_answers() {
    let q = [0; 12];
    let mut b = q.to_vec();
    b[2] = 0x81;
    b[7] = 1;
    b.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 1, 0, 4, 198, 19, 0, 18]);
    for i in 0..b.len() {
        assert!(response(&q, &b[..i]).is_none())
    }
    assert_eq!(response(&q, &b), Some(Ipv4Addr::new(198, 19, 0, 18)));
    b[24] = 1;
    assert!(response(&q, &b).is_none());
}
