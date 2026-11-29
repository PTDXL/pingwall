//! Unprivileged ICMP echo ("ping sockets", SOCK_DGRAM + IPPROTO_ICMP).
//!
//! Works without root as long as `net.ipv4.ping_group_range` includes the
//! user's group (the Fedora default is `0 2147483647`). ICMP errors such as
//! "TTL expired" and "destination unreachable" are read from the socket's
//! error queue (IP_RECVERR), which is also what makes traceroute possible.

use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::io;
use std::mem;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum IcmpErr {
    TtlExpired,
    Unreachable(u8),
    FragNeeded(u32),
    Other(u8, u8),
}

#[derive(Debug, Clone)]
pub enum Reply {
    Echo {
        from: IpAddr,
        rtt: Duration,
        ttl: Option<u8>,
        bytes: usize,
    },
    Error {
        from: Option<IpAddr>,
        rtt: Duration,
        kind: IcmpErr,
    },
    Timeout,
}

pub struct Pinger {
    sock: Socket,
    v6: bool,
    seq: u16,
    target: SockAddr,
}

fn setopt(fd: i32, level: i32, name: i32, val: i32) -> io::Result<()> {
    let r = unsafe {
        libc::setsockopt(
            fd,
            level,
            name,
            &val as *const i32 as *const libc::c_void,
            mem::size_of::<i32>() as libc::socklen_t,
        )
    };
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

impl Pinger {
    pub fn new(target: IpAddr, ttl: u32, dont_fragment: bool) -> io::Result<Self> {
        let v6 = target.is_ipv6();
        let sock = if v6 {
            Socket::new(Domain::IPV6, Type::DGRAM, Some(Protocol::ICMPV6))
        } else {
            Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::ICMPV4))
        }
        .map_err(|e| {
            if e.raw_os_error() == Some(libc::EACCES) {
                io::Error::new(
                    e.kind(),
                    "ICMP not permitted (check sysctl net.ipv4.ping_group_range)",
                )
            } else {
                e
            }
        })?;
        let fd = sock.as_raw_fd();
        if v6 {
            setopt(fd, libc::IPPROTO_IPV6, libc::IPV6_RECVERR, 1)?;
            setopt(fd, libc::IPPROTO_IPV6, libc::IPV6_RECVHOPLIMIT, 1)?;
            let pmtu = if dont_fragment {
                libc::IPV6_PMTUDISC_DO
            } else {
                libc::IPV6_PMTUDISC_DONT
            };
            let _ = setopt(fd, libc::IPPROTO_IPV6, libc::IPV6_MTU_DISCOVER, pmtu);
        } else {
            setopt(fd, libc::IPPROTO_IP, libc::IP_RECVERR, 1)?;
            setopt(fd, libc::IPPROTO_IP, libc::IP_RECVTTL, 1)?;
            let pmtu = if dont_fragment {
                libc::IP_PMTUDISC_DO
            } else {
                libc::IP_PMTUDISC_DONT
            };
            let _ = setopt(fd, libc::IPPROTO_IP, libc::IP_MTU_DISCOVER, pmtu);
        }
        sock.set_nonblocking(true)?;
        let p = Pinger {
            sock,
            v6,
            seq: (std::process::id() as u16).wrapping_mul(31),
            target: SockAddr::from(SocketAddr::new(target, 0)),
        };
        p.set_ttl(ttl)?;
        Ok(p)
    }

    pub fn set_ttl(&self, ttl: u32) -> io::Result<()> {
        let fd = self.sock.as_raw_fd();
        let ttl = ttl.clamp(1, 255) as i32;
        if self.v6 {
            setopt(fd, libc::IPPROTO_IPV6, libc::IPV6_UNICAST_HOPS, ttl)
        } else {
            setopt(fd, libc::IPPROTO_IP, libc::IP_TTL, ttl)
        }
    }

    fn build(&mut self, payload: &[u8]) -> (u16, Vec<u8>) {
        self.seq = self.seq.wrapping_add(1);
        let mut pkt = vec![0u8; 8 + payload.len()];
        pkt[0] = if self.v6 { 128 } else { 8 };
        pkt[6..8].copy_from_slice(&self.seq.to_be_bytes());
        pkt[8..].copy_from_slice(payload);
        if !self.v6 {
            let c = checksum(&pkt);
            pkt[2..4].copy_from_slice(&c.to_be_bytes());
        }
        (self.seq, pkt)
    }

    /// Send one echo request without waiting (used by flood mode).
    pub fn send_only(&mut self, payload: &[u8]) -> io::Result<()> {
        let (_, pkt) = self.build(payload);
        self.sock.send_to(&pkt, &self.target).map(|_| ())
    }

    /// Drain every pending echo reply; returns how many were received.
    pub fn drain_replies(&self) -> usize {
        let mut n = 0;
        while let Ok(Some(m)) = self.recv(0) {
            if m.data.first() == Some(&if self.v6 { 129 } else { 0 }) {
                n += 1;
            }
        }
        // Clear the error queue too, so POLLERR doesn't stick.
        while let Ok(Some(_)) = self.recv(libc::MSG_ERRQUEUE) {}
        n
    }

    /// Send one echo request and wait for its reply (or an ICMP error) until `timeout`.
    pub fn ping(&mut self, payload: &[u8], timeout: Duration) -> io::Result<Reply> {
        // Drop stale replies/errors from earlier sequence numbers.
        while let Ok(Some(_)) = self.recv(libc::MSG_ERRQUEUE) {}
        while let Ok(Some(_)) = self.recv(0) {}

        let (seq, pkt) = self.build(payload);
        let start = Instant::now();
        self.sock.send_to(&pkt, &self.target)?;
        let deadline = start + timeout;
        let fd = self.sock.as_raw_fd();
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Ok(Reply::Timeout);
            }
            let ms = (deadline - now).as_millis().clamp(1, i32::MAX as u128) as i32;
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let r = unsafe { libc::poll(&mut pfd, 1, ms) };
            if r < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            if r == 0 {
                return Ok(Reply::Timeout);
            }
            if pfd.revents & libc::POLLERR != 0 {
                while let Some(m) = self.recv(libc::MSG_ERRQUEUE)? {
                    if let Some(rep) = self.parse_error(&m, seq, start) {
                        return Ok(rep);
                    }
                }
            }
            if pfd.revents & libc::POLLIN != 0 {
                while let Some(m) = self.recv(0)? {
                    let want = if self.v6 { 129 } else { 0 };
                    if m.data.len() >= 8
                        && m.data[0] == want
                        && u16::from_be_bytes([m.data[6], m.data[7]]) == seq
                    {
                        let ttl = m.cmsgs.iter().find_map(|(lvl, ty, d)| {
                            let ok = (*lvl == libc::IPPROTO_IP && *ty == libc::IP_TTL)
                                || (*lvl == libc::IPPROTO_IPV6 && *ty == libc::IPV6_HOPLIMIT);
                            if ok && d.len() >= 4 {
                                Some(i32::from_ne_bytes([d[0], d[1], d[2], d[3]]) as u8)
                            } else {
                                None
                            }
                        });
                        return Ok(Reply::Echo {
                            from: m.from.unwrap_or_else(|| self.target_ip()),
                            rtt: start.elapsed(),
                            ttl,
                            bytes: m.data.len() - 8,
                        });
                    }
                }
            }
        }
    }

    fn target_ip(&self) -> IpAddr {
        self.target
            .as_socket()
            .map(|s| s.ip())
            .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
    }

    fn parse_error(&self, m: &Msg, seq: u16, start: Instant) -> Option<Reply> {
        if m.data.len() >= 8 && u16::from_be_bytes([m.data[6], m.data[7]]) != seq {
            return None;
        }
        for (lvl, ty, d) in &m.cmsgs {
            let is_err = (*lvl == libc::IPPROTO_IP && *ty == libc::IP_RECVERR)
                || (*lvl == libc::IPPROTO_IPV6 && *ty == libc::IPV6_RECVERR);
            if !is_err || d.len() < 16 {
                continue;
            }
            let errno = u32::from_ne_bytes([d[0], d[1], d[2], d[3]]) as i32;
            let origin = d[4];
            let etype = d[5];
            let code = d[6];
            let info = u32::from_ne_bytes([d[8], d[9], d[10], d[11]]);
            let from = parse_sockaddr(&d[16..]);
            let kind = match (origin, self.v6, etype) {
                (2, false, 11) | (3, true, 3) => IcmpErr::TtlExpired,
                (2, false, 3) if code == 4 => IcmpErr::FragNeeded(info),
                (2, false, 3) | (3, true, 1) => IcmpErr::Unreachable(code),
                (3, true, 2) => IcmpErr::FragNeeded(info),
                (1, _, _) if errno == libc::EMSGSIZE => IcmpErr::FragNeeded(info),
                _ => IcmpErr::Other(etype, code),
            };
            return Some(Reply::Error {
                from,
                rtt: start.elapsed(),
                kind,
            });
        }
        None
    }

    fn recv(&self, flags: i32) -> io::Result<Option<Msg>> {
        let mut buf = [0u8; 70000];
        let mut cbuf = [0u8; 512];
        let mut addr: libc::sockaddr_storage = unsafe { mem::zeroed() };
        let mut iov = libc::iovec {
            iov_base: buf.as_mut_ptr() as *mut libc::c_void,
            iov_len: buf.len(),
        };
        let mut mh: libc::msghdr = unsafe { mem::zeroed() };
        mh.msg_name = &mut addr as *mut _ as *mut libc::c_void;
        mh.msg_namelen = mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
        mh.msg_iov = &mut iov;
        mh.msg_iovlen = 1;
        mh.msg_control = cbuf.as_mut_ptr() as *mut libc::c_void;
        mh.msg_controllen = cbuf.len();
        let n = unsafe {
            libc::recvmsg(self.sock.as_raw_fd(), &mut mh, flags | libc::MSG_DONTWAIT)
        };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::WouldBlock {
                return Ok(None);
            }
            // With IP_RECVERR a pending error makes a normal recv fail; the
            // details are in the error queue, so just report "nothing".
            if flags & libc::MSG_ERRQUEUE == 0 {
                return Ok(None);
            }
            return Err(e);
        }
        let mut cmsgs = Vec::new();
        unsafe {
            let mut c = libc::CMSG_FIRSTHDR(&mh);
            while !c.is_null() {
                let len = (*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                let p = libc::CMSG_DATA(c);
                let data = std::slice::from_raw_parts(p, len).to_vec();
                cmsgs.push(((*c).cmsg_level, (*c).cmsg_type, data));
                c = libc::CMSG_NXTHDR(&mh, c);
            }
        }
        let from = if mh.msg_namelen > 0 {
            let raw = unsafe {
                std::slice::from_raw_parts(
                    &addr as *const _ as *const u8,
                    mh.msg_namelen as usize,
                )
            };
            parse_sockaddr(raw)
        } else {
            None
        };
        Ok(Some(Msg {
            data: buf[..n as usize].to_vec(),
            from,
            cmsgs,
        }))
    }
}

struct Msg {
    data: Vec<u8>,
    from: Option<IpAddr>,
    cmsgs: Vec<(i32, i32, Vec<u8>)>,
}

fn parse_sockaddr(b: &[u8]) -> Option<IpAddr> {
    if b.len() < 2 {
        return None;
    }
    let family = u16::from_ne_bytes([b[0], b[1]]) as i32;
    match family {
        libc::AF_INET if b.len() >= 8 => Some(IpAddr::V4(Ipv4Addr::new(b[4], b[5], b[6], b[7]))),
        libc::AF_INET6 if b.len() >= 24 => {
            let mut o = [0u8; 16];
            o.copy_from_slice(&b[8..24]);
            Some(IpAddr::V6(Ipv6Addr::from(o)))
        }
        _ => None,
    }
}

fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    for ch in data.chunks(2) {
        let w = if ch.len() == 2 {
            u16::from_be_bytes([ch[0], ch[1]])
        } else {
            u16::from_be_bytes([ch[0], 0])
        };
        sum += w as u32;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

pub fn describe_unreachable(v6: bool, code: u8) -> &'static str {
    if v6 {
        match code {
            0 => "No route to destination",
            1 => "Communication administratively prohibited",
            3 => "Destination host unreachable",
            4 => "Destination port unreachable",
            _ => "Destination unreachable",
        }
    } else {
        match code {
            0 => "Destination net unreachable",
            1 => "Destination host unreachable",
            2 => "Destination protocol unreachable",
            3 => "Destination port unreachable",
            9 | 10 | 13 => "Communication administratively prohibited",
            _ => "Destination unreachable",
        }
    }
}
