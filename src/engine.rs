//! Probe workers: each probe runs in its own thread and reports back through a channel.

use crate::config::{Config, LatencyMode};
use crate::icmp::{describe_unreachable, IcmpErr, Pinger, Reply};
use crossbeam_channel::Sender;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProbeKind {
    Ping,
    Dns,
    Traceroute,
}

impl ProbeKind {
    pub fn label(self) -> &'static str {
        match self {
            ProbeKind::Ping => "Ping",
            ProbeKind::Dns => "DNS",
            ProbeKind::Traceroute => "Trace",
        }
    }
    pub fn button(self) -> &'static str {
        match self {
            ProbeKind::Ping => "Ping",
            ProbeKind::Dns => "Look Up",
            ProbeKind::Traceroute => "Trace",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            ProbeKind::Ping => "Hostname, IP or host:port",
            ProbeKind::Dns => "Hostname or IP to look up",
            ProbeKind::Traceroute => "Hostname or IP to trace",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Inactive,
    Up,
    Down,
    Slow,
    Indeterminate,
    Error,
}

impl Status {
    pub fn glyph(self) -> &'static str {
        match self {
            Status::Inactive => "○",
            Status::Up => "✔",
            Status::Down => "✖",
            Status::Slow => "◔",
            Status::Indeterminate => "?",
            Status::Error => "⚠",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Hop {
    pub hop: u32,
    pub ip: Option<IpAddr>,
    pub name: String,
    pub rtt: Option<Duration>,
    pub note: String,
}

pub enum Msg {
    Line(u64, String),
    Stats(u64, u64, u64, u64),
    Status(u64, Status),
    Hop(u64, Hop),
    Flood(u64, u64, u64),
    Stopped(u64),
}

#[derive(Clone)]
pub struct Settings {
    pub interval: Duration,
    pub timeout: Duration,
    pub down_after: u32,
    pub latency_mode: LatencyMode,
    pub latency_ms: u32,
    pub slow_after: u32,
    pub ttl: u32,
    pub payload: Vec<u8>,
    pub dont_fragment: bool,
}

impl Settings {
    pub fn from_config(c: &Config) -> Self {
        Settings {
            interval: Duration::from_secs(c.interval_secs()),
            timeout: Duration::from_secs(c.ping_timeout.clamp(1, 99) as u64),
            down_after: c.down_after.max(1),
            latency_mode: c.latency_mode,
            latency_ms: c.latency_threshold_ms,
            slow_after: c.slow_after.max(1),
            ttl: c.ttl.clamp(1, 255),
            payload: c.payload(),
            dont_fragment: c.dont_fragment,
        }
    }
}

pub struct Handle {
    stop: Arc<AtomicBool>,
}

impl Handle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Ctx {
    id: u64,
    tx: Sender<Msg>,
    repaint: egui::Context,
    stop: Arc<AtomicBool>,
}

impl Ctx {
    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        self.repaint.request_repaint();
    }
    fn line(&self, s: impl Into<String>) {
        let ts = jiff::ZonedDateTime::now().strftime("%H:%M:%S");
        self.send(Msg::Line(self.id, format!("[{ts}] {}", s.into())));
    }
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    /// Sleep until `until`, waking early if stopped. Returns false if stopped.
    fn sleep_until(&self, until: Instant) -> bool {
        while Instant::now() < until {
            if self.stopped() {
                return false;
            }
            let left = until.saturating_duration_since(Instant::now());
            std::thread::sleep(left.min(Duration::from_millis(50)));
        }
        !self.stopped()
    }
}

pub fn spawn(
    id: u64,
    kind: ProbeKind,
    host: String,
    settings: Settings,
    tx: Sender<Msg>,
    repaint: egui::Context,
) -> Handle {
    let stop = Arc::new(AtomicBool::new(false));
    let ctx = Ctx {
        id,
        tx,
        repaint,
        stop: stop.clone(),
    };
    std::thread::Builder::new()
        .name(format!("probe-{id}"))
        .spawn(move || {
            match kind {
                ProbeKind::Ping => match split_host_port(&host) {
                    Some((h, port)) => tcp_worker(&ctx, &h, port, &settings),
                    None => ping_worker(&ctx, host.trim(), &settings),
                },
                ProbeKind::Dns => dns_worker(&ctx, host.trim()),
                ProbeKind::Traceroute => trace_worker(&ctx, host.trim(), &settings),
            }
            ctx.send(Msg::Stopped(ctx.id));
        })
        .expect("spawn probe thread");
    Handle { stop }
}

pub fn spawn_flood(id: u64, host: String, settings: Settings, tx: Sender<Msg>, repaint: egui::Context) -> Handle {
    let stop = Arc::new(AtomicBool::new(false));
    let ctx = Ctx { id, tx, repaint, stop: stop.clone() };
    std::thread::spawn(move || {
        flood_worker(&ctx, host.trim(), &settings);
        ctx.send(Msg::Stopped(ctx.id));
    });
    Handle { stop }
}

/// "host:port", "[v6]:port" → Some((host, port)). Bare IPv6 addresses → None.
pub fn split_host_port(s: &str) -> Option<(String, u16)> {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('[') {
        let (h, p) = rest.split_once("]:")?;
        return Some((h.to_string(), p.parse().ok()?));
    }
    if s.matches(':').count() == 1 {
        let (h, p) = s.split_once(':')?;
        return Some((h.to_string(), p.parse().ok()?));
    }
    None
}

pub fn resolve(host: &str) -> std::io::Result<IpAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(ip);
    }
    let addrs: Vec<SocketAddr> = (host, 0).to_socket_addrs()?.collect();
    addrs
        .iter()
        .find(|a| a.is_ipv4())
        .or_else(|| addrs.first())
        .map(|a| a.ip())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no address"))
}

fn update_status(ctx: &Ctx, cur: &mut Status, new: Status) {
    if *cur != new {
        *cur = new;
        ctx.send(Msg::Status(ctx.id, new));
    }
}

fn miss_status(cur: Status, misses: u32, down_after: u32) -> Status {
    if misses >= down_after {
        Status::Down
    } else if cur == Status::Down {
        Status::Down
    } else {
        Status::Indeterminate
    }
}

fn ping_worker(ctx: &Ctx, host: &str, s: &Settings) {
    let mut status = Status::Inactive;
    let (mut sent, mut recv, mut lost) = (0u64, 0u64, 0u64);
    let mut misses = 0u32;
    let mut slow_count = 0u32;
    let mut min_rtt: Option<Duration> = None;
    let mut pinger: Option<(IpAddr, Pinger)> = None;

    loop {
        let tick = Instant::now();
        if pinger.is_none() {
            match resolve(host) {
                Ok(ip) => match Pinger::new(ip, s.ttl, s.dont_fragment) {
                    Ok(p) => {
                        if ip.to_string() != host {
                            ctx.line(format!("Pinging {host} [{ip}] with {} bytes of data:", s.payload.len()));
                        } else {
                            ctx.line(format!("Pinging {ip} with {} bytes of data:", s.payload.len()));
                        }
                        pinger = Some((ip, p));
                    }
                    Err(e) => {
                        ctx.line(format!("Error: {e}"));
                        update_status(ctx, &mut status, Status::Error);
                        return;
                    }
                },
                Err(_) => {
                    ctx.line("Unable to resolve hostname.");
                    update_status(ctx, &mut status, Status::Error);
                }
            }
        }

        if let Some((ip, p)) = pinger.as_mut() {
            let v6 = ip.is_ipv6();
            sent += 1;
            ctx.send(Msg::Stats(ctx.id, sent, recv, lost));
            match p.ping(&s.payload, s.timeout) {
                Ok(Reply::Echo { from, rtt, ttl, bytes }) => {
                    recv += 1;
                    misses = 0;
                    let ms = rtt.as_secs_f64() * 1000.0;
                    let ms_txt = if ms < 1.0 { "<1 ms".to_string() } else { format!("{:.0} ms", ms) };
                    let ttl_txt = ttl.map(|t| format!("  ttl {t}")).unwrap_or_default();
                    let _ = bytes;
                    let _ = ttl_txt;
                    ctx.line(format!("Reply from {from}  {ms_txt}"));
                    let best = *min_rtt.get_or_insert(rtt);
                    if rtt < best {
                        min_rtt = Some(rtt);
                    }
                    let thr = Duration::from_millis(s.latency_ms as u64);
                    let is_slow = match s.latency_mode {
                        LatencyMode::Off => false,
                        LatencyMode::Fixed => rtt >= thr,
                        LatencyMode::Dynamic => rtt > min_rtt.unwrap_or(rtt) + thr,
                    };
                    slow_count = if is_slow { slow_count + 1 } else { 0 };
                    let new = if slow_count >= s.slow_after { Status::Slow } else { Status::Up };
                    update_status(ctx, &mut status, new);
                }
                Ok(Reply::Timeout) => {
                    lost += 1;
                    misses += 1;
                    ctx.line("Request timed out.");
                    { let ns = miss_status(status, misses, s.down_after); update_status(ctx, &mut status, ns); }
                }
                Ok(Reply::Error { from, kind, .. }) => {
                    lost += 1;
                    misses += 1;
                    let src = from.map(|f| format!("Reply from {f}: ")).unwrap_or_default();
                    let txt = match kind {
                        IcmpErr::TtlExpired => "TTL expired in transit.".to_string(),
                        IcmpErr::Unreachable(c) => format!("{}.", describe_unreachable(v6, c)),
                        IcmpErr::FragNeeded(mtu) if mtu > 0 => {
                            format!("Packet needs to be fragmented but DF set (MTU {mtu}).")
                        }
                        IcmpErr::FragNeeded(_) => "Packet needs to be fragmented but DF set.".into(),
                        IcmpErr::Other(t, c) => format!("ICMP error type {t} code {c}."),
                    };
                    ctx.line(format!("{src}{txt}"));
                    { let ns = miss_status(status, misses, s.down_after); update_status(ctx, &mut status, ns); }
                }
                Err(e) => {
                    lost += 1;
                    misses += 1;
                    let txt = if e.raw_os_error() == Some(libc::EMSGSIZE) {
                        "Packet needs to be fragmented but DF set.".to_string()
                    } else if e.raw_os_error() == Some(libc::ENETUNREACH) {
                        "General failure (network unreachable).".to_string()
                    } else {
                        format!("General failure: {e}")
                    };
                    ctx.line(txt);
                    { let ns = miss_status(status, misses, s.down_after); update_status(ctx, &mut status, ns); }
                }
            }
            ctx.send(Msg::Stats(ctx.id, sent, recv, lost));
        }

        if !ctx.sleep_until(tick + s.interval) {
            return;
        }
    }
}

fn tcp_worker(ctx: &Ctx, host: &str, port: u16, s: &Settings) {
    let mut status = Status::Inactive;
    let (mut sent, mut recv, mut lost) = (0u64, 0u64, 0u64);
    let mut misses = 0u32;
    let mut announced = false;
    loop {
        let tick = Instant::now();
        match resolve(host) {
            Ok(ip) => {
                if !announced {
                    ctx.line(format!("Probing TCP port {port} on {host} [{ip}]:"));
                    announced = true;
                }
                sent += 1;
                ctx.send(Msg::Stats(ctx.id, sent, recv, lost));
                let start = Instant::now();
                match TcpStream::connect_timeout(&SocketAddr::new(ip, port), s.timeout) {
                    Ok(_) => {
                        recv += 1;
                        misses = 0;
                        let ms = start.elapsed().as_secs_f64() * 1000.0;
                        ctx.line(format!("Port {port} open  [{ms:.0} ms]"));
                        update_status(ctx, &mut status, Status::Up);
                    }
                    Err(e) => {
                        lost += 1;
                        misses += 1;
                        let why = match e.kind() {
                            std::io::ErrorKind::TimedOut => "timed out",
                            std::io::ErrorKind::ConnectionRefused => "closed",
                            _ => "unreachable",
                        };
                        ctx.line(format!("Port {port} {why}"));
                        { let ns = miss_status(status, misses, s.down_after); update_status(ctx, &mut status, ns); }
                    }
                }
                ctx.send(Msg::Stats(ctx.id, sent, recv, lost));
            }
            Err(_) => {
                ctx.line("Unable to resolve hostname.");
                update_status(ctx, &mut status, Status::Error);
            }
        }
        if !ctx.sleep_until(tick + s.interval) {
            return;
        }
    }
}

fn dns_worker(ctx: &Ctx, host: &str) {
    let start = Instant::now();
    if let Ok(ip) = host.parse::<IpAddr>() {
        ctx.line(format!("Reverse lookup for {ip}:"));
        match dns_lookup::lookup_addr(&ip) {
            Ok(name) if name != ip.to_string() => {
                ctx.line(format!("  {name}"));
                ctx.line(format!("Completed in {} ms", start.elapsed().as_millis()));
                ctx.send(Msg::Status(ctx.id, Status::Up));
            }
            _ => {
                ctx.line("  No PTR record found.");
                ctx.send(Msg::Status(ctx.id, Status::Down));
            }
        }
        return;
    }
    ctx.line(format!("Looking up {host}:"));
    match dns_lookup::lookup_host(host) {
        Ok(addrs) => {
            let mut seen: Vec<IpAddr> = Vec::new();
            for a in addrs {
                if !seen.contains(&a) {
                    seen.push(a);
                }
            }
            seen.sort_by_key(|a| a.is_ipv6());
            for a in &seen {
                ctx.line(format!("  {a}"));
            }
            ctx.line(format!("{} address(es), {} ms", seen.len(), start.elapsed().as_millis()));
            ctx.send(Msg::Status(ctx.id, Status::Up));
        }
        Err(_) => {
            ctx.line("  Unable to resolve hostname.");
            ctx.send(Msg::Status(ctx.id, Status::Down));
        }
    }
}

pub const MAX_HOPS: u32 = 30;

fn trace_worker(ctx: &Ctx, host: &str, s: &Settings) {
    let ip = match resolve(host) {
        Ok(ip) => ip,
        Err(_) => {
            ctx.line("Unable to resolve hostname.");
            ctx.send(Msg::Status(ctx.id, Status::Error));
            return;
        }
    };
    let mut p = match Pinger::new(ip, 1, false) {
        Ok(p) => p,
        Err(e) => {
            ctx.line(format!("Error: {e}"));
            ctx.send(Msg::Status(ctx.id, Status::Error));
            return;
        }
    };
    ctx.line(format!("Tracing route to {host} [{ip}], max {MAX_HOPS} hops:"));
    ctx.send(Msg::Status(ctx.id, Status::Indeterminate));
    let payload: Vec<u8> = s.payload.iter().copied().take(32).collect();
    for ttl in 1..=MAX_HOPS {
        if ctx.stopped() {
            return;
        }
        let _ = p.set_ttl(ttl);
        let (hop_ip, rtt, note, done) = match p.ping(&payload, s.timeout) {
            Ok(Reply::Echo { from, rtt, .. }) => (Some(from), Some(rtt), String::new(), true),
            Ok(Reply::Error { from, rtt, kind: IcmpErr::TtlExpired }) => (from, Some(rtt), String::new(), false),
            Ok(Reply::Error { from, rtt, kind: IcmpErr::Unreachable(c) }) => {
                (from, Some(rtt), describe_unreachable(ip.is_ipv6(), c).to_string(), true)
            }
            Ok(Reply::Error { from, rtt, .. }) => (from, Some(rtt), "ICMP error".into(), false),
            Ok(Reply::Timeout) => (None, None, "Request timed out.".into(), false),
            Err(e) => (None, None, format!("{e}"), false),
        };
        let name = hop_ip
            .and_then(|a| dns_lookup::lookup_addr(&a).ok())
            .filter(|n| Some(n.as_str()) != hop_ip.map(|a| a.to_string()).as_deref())
            .unwrap_or_default();
        let rtt_txt = rtt
            .map(|r| format!("{:>5.0} ms", r.as_secs_f64() * 1000.0))
            .unwrap_or_else(|| "    *   ".into());
        let addr_txt = match (hop_ip, name.is_empty()) {
            (Some(a), true) => a.to_string(),
            (Some(a), false) => format!("{name} [{a}]"),
            (None, _) => note.clone(),
        };
        ctx.line(format!("{ttl:>2}  {rtt_txt}  {addr_txt}"));
        ctx.send(Msg::Hop(
            ctx.id,
            Hop { hop: ttl, ip: hop_ip, name, rtt, note },
        ));
        if done {
            let reached = hop_ip == Some(ip);
            ctx.line(if reached { "Trace complete." } else { "Trace stopped." });
            ctx.send(Msg::Status(ctx.id, if reached { Status::Up } else { Status::Down }));
            return;
        }
    }
    ctx.line("Trace complete (max hops reached).");
    ctx.send(Msg::Status(ctx.id, Status::Down));
}

fn flood_worker(ctx: &Ctx, host: &str, s: &Settings) {
    let ip = match resolve(host) {
        Ok(ip) => ip,
        Err(_) => {
            ctx.line("Unable to resolve hostname.");
            return;
        }
    };
    let mut p = match Pinger::new(ip, s.ttl, s.dont_fragment) {
        Ok(p) => p,
        Err(e) => {
            ctx.line(format!("Error: {e}"));
            return;
        }
    };
    ctx.line(format!("Flooding {host} [{ip}] with {} byte packets.", s.payload.len()));
    let (mut sent, mut recv) = (0u64, 0u64);
    let mut last = Instant::now();
    while !ctx.stopped() {
        for _ in 0..64 {
            if p.send_only(&s.payload).is_ok() {
                sent += 1;
            }
        }
        recv += p.drain_replies() as u64;
        if last.elapsed() >= Duration::from_millis(200) {
            ctx.send(Msg::Flood(ctx.id, sent, recv));
            last = Instant::now();
        }
        std::thread::yield_now();
    }
    std::thread::sleep(Duration::from_millis(200));
    recv += p.drain_replies() as u64;
    ctx.send(Msg::Flood(ctx.id, sent, recv));
    ctx.line(format!("Stopped. Sent {sent}, received {recv}."));
}
