//! A name for this computer that stays when its address changes: `deezrust-<random>.local`.
//!
//! The web app belongs, for a browser, to the address it was opened at: its storage and its icon
//! are lost when the router gives this computer another one. So the web app moves to this name as
//! soon as it sees that the phone finds it (`web/link.js`); the QR code keeps the address, which
//! works everywhere.
//!
//! It is multicast DNS (RFC 6762), the part of it that takes: iPhones ask for `.local` names that
//! way, and Android since the end of 2021. We answer for this one name, to the local network, and
//! announce no service. The name is drawn at random (50 bits), so that no two computers share one:
//! it is not probed for.
//!
//! Port 5353 is everyone's: the system has its own responder on it (Avahi, systemd-resolved,
//! Windows' DNS client), and so do browsers. Each gets a copy of what is sent to the group.
use crate::limits::Bucket;
use crate::{crypto, net};
use socket2::{Domain, Protocol, SockRef, Socket, Type};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket as StdSocket};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::time;

const PORT: u16 = 5353;
const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
/// How often to look whether this computer changed networks.
const WATCH: Duration = Duration::from_secs(5);
/// Answers: at once, then per second. A phone asks a few times at most.
const BURST: f64 = 40.0;
const PER_SECOND: f64 = 10.0;

const PREFIX: &str = "deezrust-";
const SUFFIX: &str = ".local";
const LETTERS: usize = 10;

/// A new name.
pub fn random() -> io::Result<String> {
    let code = crypto::random_code()?;
    Ok(format!("{PREFIX}{}{SUFFIX}", &code[..LETTERS]))
}

/// Whether `host` is a name that [`random`] makes: the file it is read from may say anything.
pub fn is_ours(host: &str) -> bool {
    let letters = host.strip_prefix(PREFIX);
    let letters = letters.and_then(|l| l.strip_suffix(SUFFIX));
    letters.is_some_and(|l| l.len() == LETTERS && l.bytes().all(|b| b.is_ascii_alphanumeric()))
}

const A: u16 = 1;
const NSEC: u16 = 47;
const AAAA: u16 = 28;
const ANY: u16 = 255;
const INTERNET: u16 = 1;
/// The first bit of a class: "answer me alone" in a question, "forget the others" in an answer.
const TOP: u16 = 0x8000;
/// For an answer, in seconds. RFC 6762 wants two minutes for an address.
const LIFE: u32 = 120;
/// For who speaks plain DNS (Android does), and will not hear that the address changed.
const SHORT_LIFE: u32 = 10;

/// What is asked of us in a packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
    id: u16,
    kind: u16,
    /// The answer goes to who asked, not to everyone.
    alone: bool,
}

/// Reads a packet from anyone: None when it does not ask for `host`.
fn asked(packet: &[u8], host: &str) -> Option<Asked> {
    let word = |at: usize| Some(u16::from_be_bytes([*packet.get(at)?, *packet.get(at + 1)?]));
    // A question, and a plain one: the bit of the answers and the operation are 0.
    if word(2)? & 0xF800 != 0 {
        return None;
    }
    let mut at = 12;
    let mut found: Option<Asked> = None;
    // Each question takes five bytes at least: the packet ends first.
    for _ in 0..word(4)? {
        let (ours, end) = read_name(packet, at, host)?;
        let (kind, class) = (word(end)?, word(end + 2)?);
        at = end + 4;
        if !ours || !matches!(class & !TOP, INTERNET | ANY) || !matches!(kind, A | AAAA | ANY) {
            continue;
        }
        // For both of its addresses at once: the answer to the first covers the second.
        let kind = if kind == AAAA { AAAA } else { A };
        let kind = found.map_or(kind, |f| f.kind.min(kind));
        let alone = class & TOP != 0 && found.is_none_or(|f| f.alone);
        let id = word(0)?;
        found = Some(Asked { id, kind, alone });
    }
    found
}

/// Whether the name at `at` is `host`, and where it ends.
fn read_name(packet: &[u8], mut at: usize, host: &str) -> Option<(bool, usize)> {
    let mut wanted = host.split('.');
    let mut ours = true;
    let mut end = None;
    // A pointer only goes back, so this ends; and no name is this long.
    for _ in 0..128 {
        let length = usize::from(*packet.get(at)?);
        match length {
            0 => return Some((ours && wanted.next().is_none(), end.unwrap_or(at + 1))),
            1..=63 => {
                let label = packet.get(at + 1..at + 1 + length)?;
                let same = |w: &str| w.as_bytes().eq_ignore_ascii_case(label);
                ours &= wanted.next().is_some_and(same);
                at += 1 + length;
            }
            0xC0..=0xFF => {
                let to = (length & 0x3F) << 8 | usize::from(*packet.get(at + 1)?);
                end.get_or_insert(at + 2);
                if to >= at {
                    return None;
                }
                at = to;
            }
            _ => return None,
        }
    }
    None
}

/// A packet being written, whose only name is `host`.
struct Writer(Vec<u8>);

impl Writer {
    fn new(id: u16, questions: u16, answers: u16, more: u16) -> Self {
        let mut packet = Self(Vec::with_capacity(128));
        // An answer, from who decides of this name.
        for word in [id, 0x8400, questions, answers, 0, more] {
            packet.word(word);
        }
        packet
    }

    fn word(&mut self, word: u16) {
        self.0.extend(word.to_be_bytes());
    }

    fn name(&mut self, host: &str) {
        for label in host.split('.') {
            self.0.push(label.len() as u8);
            self.0.extend(label.as_bytes());
        }
        self.0.push(0);
    }

    fn record(&mut self, host: &str, kind: u16, class: u16, life: u32, data: &[u8]) {
        self.name(host);
        self.word(kind);
        self.word(class);
        self.0.extend(life.to_be_bytes());
        self.word(data.len() as u16);
        self.0.extend(data);
    }

    /// This name has an IPv4 address and nothing else: without this, a phone waits for an IPv6
    /// address before it goes on.
    fn only_ipv4(&mut self, host: &str) {
        let mut data = Self(Vec::new());
        data.name(host);
        // The types 0 to 7, in one byte: the second bit is A's.
        data.0.extend([0, 1, 0x40]);
        self.record(host, NSEC, INTERNET | TOP, LIFE, &data.0);
    }
}

/// The answer as every mDNS responder gives it.
fn answer(host: &str, address: Ipv4Addr, kind: u16) -> Vec<u8> {
    let has_address = kind != AAAA;
    let mut packet = Writer::new(0, 0, 1, u16::from(has_address));
    if has_address {
        packet.record(host, A, INTERNET | TOP, LIFE, &address.octets());
    }
    packet.only_ipv4(host);
    packet.0
}

/// The answer to who asked as one asks a DNS server, from a port of its own (section 6.7).
fn plain_answer(host: &str, address: Ipv4Addr, asked: Asked) -> Vec<u8> {
    let has_address = asked.kind != AAAA;
    let mut packet = Writer::new(asked.id, 1, u16::from(has_address), 0);
    packet.name(host);
    packet.word(asked.kind);
    packet.word(INTERNET);
    if has_address {
        packet.record(host, A, INTERNET, SHORT_LIFE, &address.octets());
    }
    packet.0
}

/// What to send, and to whom, for a packet that came from `peer`. `reached_at` says which of our
/// addresses a peer can use.
fn reply(
    packet: &[u8],
    peer: SocketAddr,
    host: &str,
    reached_at: impl FnOnce(SocketAddr) -> Option<Ipv4Addr>,
) -> Option<(Vec<u8>, SocketAddr, Ipv4Addr)> {
    let asked = asked(packet, host)?;
    let address = net::is_local(peer.ip()).then(|| reached_at(peer))??;
    Some(if peer.port() != PORT {
        (plain_answer(host, address, asked), peer, address)
    } else if asked.alone {
        (answer(host, address, asked.kind), peer, address)
    } else {
        (answer(host, address, asked.kind), group(), address)
    })
}

fn group() -> SocketAddr {
    (GROUP, PORT).into()
}

/// The address of ours that `peer` talks to: the one the system would answer it from.
fn reached_at(peer: SocketAddr) -> Option<Ipv4Addr> {
    let socket = StdSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // Sends nothing: it only picks the route.
    socket.connect(peer).ok()?;
    let IpAddr::V4(ip) = socket.local_addr().ok()?.ip() else {
        return None;
    };
    // Not to a container or a virtual machine of this computer.
    addresses().contains(&ip).then_some(ip)
}

fn addresses() -> Vec<Ipv4Addr> {
    let v4 = |ip| match ip {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    };
    let addresses = net::addresses().into_iter();
    addresses.filter_map(|a| v4(a.ip)).collect()
}

fn open() -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    // Shared with the others.
    socket.set_reuse_address(true)?;
    // What is sent to this computer alone on that port is for the system's responder. Bound to
    // the group, we only get what everyone gets; Windows does not know how.
    let ip = if cfg!(windows) {
        Ipv4Addr::UNSPECIFIED
    } else {
        GROUP
    };
    socket.bind(&SocketAddrV4::new(ip, PORT).into())?;
    // As the norm wants; it stays on the local network whatever this says.
    socket.set_multicast_ttl_v4(255)?;
    socket.set_ttl_v4(255)?;
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

/// Sends to everyone on the network of `from`.
async fn tell_all(socket: &UdpSocket, packet: &[u8], from: Ipv4Addr) {
    let sent = match SockRef::from(socket).set_multicast_if_v4(&from) {
        Ok(()) => socket.send_to(packet, group()).await.map(drop),
        Err(error) => Err(error),
    };
    if let Err(error) = sent {
        tracing::debug!(%error, "cannot announce the name");
    }
}

/// Answers for `host` until it is dropped. Without the port, or without a network, tries again
/// later: the phones that know the address do without the name.
pub async fn answer_for(host: String) {
    loop {
        match open() {
            Ok(socket) => {
                let error = serve(&socket, &host).await;
                tracing::debug!(%error, "the name of the remote is out of order");
            }
            Err(error) => tracing::debug!(%error, "cannot answer for the name of the remote"),
        }
        time::sleep(WATCH).await;
    }
}

async fn serve(socket: &UdpSocket, host: &str) -> io::Error {
    let mut known = Vec::new();
    let mut announce_again = false;
    let mut watch = time::interval(WATCH);
    watch.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
    let mut allowed = Bucket::new(BURST, PER_SECOND, Instant::now());
    let mut failures = 0;
    // The largest that fits in a packet of an ordinary network; longer ones are cut, and unread.
    let mut buffer = [0; 1500];
    loop {
        let received = tokio::select! {
            _ = watch.tick() => {
                let now = addresses();
                for address in &now {
                    // Refused when it is done already. Done again each time: a card that slept
                    // may have forgotten.
                    let _ = socket.join_multicast_v4(GROUP, *address);
                }
                // The phones forget the old address at once. Twice: it may get lost.
                let changed = now != known;
                if changed || announce_again {
                    for address in &now {
                        tell_all(socket, &answer(host, *address, A), *address).await;
                    }
                }
                announce_again = changed;
                known = now;
                continue;
            }
            received = socket.recv_from(&mut buffer) => received,
        };
        let (length, peer) = match received {
            Ok(received) => received,
            // Windows says here that someone we answered is gone.
            Err(_) if failures < 20 => {
                failures += 1;
                time::sleep(Duration::from_millis(50)).await;
                continue;
            }
            Err(error) => return error,
        };
        failures = 0;
        let may = |peer| allowed.take(Instant::now()).then(|| reached_at(peer))?;
        let Some((packet, to, from)) = reply(&buffer[..length], peer, host, may) else {
            continue;
        };
        if to == group() {
            tell_all(socket, &packet, from).await;
        } else {
            let _ = socket.send_to(&packet, to).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "deezrust-0123456789.local";
    const HERE: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 20);

    /// A question for `name`, as phones ask it.
    fn question(id: u16, name: &str, kinds: &[u16], class: u16) -> Vec<u8> {
        let mut packet = Writer(Vec::new());
        for word in [id, 0, kinds.len() as u16, 0, 0, 0] {
            packet.word(word);
        }
        for (i, kind) in kinds.iter().enumerate() {
            if i == 0 {
                packet.name(name);
            } else {
                // The same name, by a pointer to the first.
                packet.word(0xC00C);
            }
            packet.word(*kind);
            packet.word(class);
        }
        packet.0
    }

    fn ask(packet: &[u8], peer: &str) -> Option<(Vec<u8>, SocketAddr)> {
        let reply = reply(packet, peer.parse().unwrap(), HOST, |_| Some(HERE))?;
        Some((reply.0, reply.1))
    }

    #[test]
    fn names_are_random_and_recognised() {
        let (a, b) = (random().unwrap(), random().unwrap());
        assert_ne!(a, b);
        assert!(is_ours(&a) && is_ours(HOST));
        for other in [
            "",
            "evil.example",
            "deezrust-.local",
            "deezrust-0123456789.local.evil.example",
            "deezrust-01234.6789.local",
            "deezrust-012345678é.local",
            "bureau.local",
        ] {
            assert!(!is_ours(other), "{other}");
        }
    }

    #[test]
    fn an_iphone_is_answered_with_everyone() {
        let packet = question(0, "DeezRust-0123456789.LOCAL", &[A, AAAA], INTERNET);
        let (answer, to) = ask(&packet, "192.168.1.35:5353").unwrap();
        assert_eq!(to, group());
        // An answer, of ours, with one address and what it says there is not.
        assert_eq!(answer[..12], [0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 1]);
        let name = 12 + HOST.len() + 2;
        let address = [0, 1, 0x80, 1, 0, 0, 0, 120, 0, 4, 192, 168, 1, 20];
        assert_eq!(answer[name..name + 14], address);
        assert_eq!(answer[answer.len() - 3..], [0, 1, 0x40]);

        // To itself, when it asks so; without an address, when it only wants IPv6.
        let packet = question(0, HOST, &[AAAA], INTERNET | TOP);
        let (answer, to) = ask(&packet, "192.168.1.35:5353").unwrap();
        assert_eq!(to.to_string(), "192.168.1.35:5353");
        assert_eq!(answer[4..12], [0, 0, 0, 1, 0, 0, 0, 0]);
        assert_eq!(answer[name..name + 2], [0, 47]);
    }

    #[test]
    fn an_android_is_answered_as_by_a_dns_server() {
        let packet = question(0xBEEF, HOST, &[A], INTERNET);
        let (answer, to) = ask(&packet, "192.168.1.36:40001").unwrap();
        assert_eq!(to.port(), 40001);
        assert_eq!(answer[..12], [0xBE, 0xEF, 0x84, 0, 0, 1, 0, 1, 0, 0, 0, 0]);
        // The question, as it was, then the address, for a short time.
        assert_eq!(answer[12..packet.len()], packet[12..]);
        let end = [0, 1, 0, 1, 0, 0, 0, 10, 0, 4, 192, 168, 1, 20];
        assert_eq!(answer[answer.len() - 14..], end);

        let packet = question(7, HOST, &[AAAA], INTERNET);
        let (answer, _) = ask(&packet, "192.168.1.36:40001").unwrap();
        assert_eq!(answer[4..12], [0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(answer.len(), packet.len());
    }

    #[test]
    fn nobody_else_is_answered() {
        let phone = "192.168.1.35:5353";
        for name in [
            "bureau.local",
            "deezrust-0123456789",
            "0123456789.local",
            "deezrust-0123456789.local.evil",
            "x.deezrust-0123456789.local",
        ] {
            assert_eq!(ask(&question(0, name, &[A], INTERNET), phone), None);
        }
        // Another kind of record, another class, an answer, another operation.
        assert_eq!(ask(&question(0, HOST, &[16], INTERNET), phone), None);
        assert_eq!(ask(&question(0, HOST, &[A], 3), phone), None);
        for flags in [0x84, 0x08] {
            let mut packet = question(0, HOST, &[A], INTERNET);
            packet[2] = flags;
            assert_eq!(ask(&packet, phone), None);
        }
        // From the internet, or from a network that no address of ours is on.
        let packet = question(0, HOST, &[A], INTERNET);
        assert_eq!(ask(&packet, "8.8.8.8:5353"), None);
        let peer = phone.parse().unwrap();
        assert_eq!(reply(&packet, peer, HOST, |_| None), None);
    }

    #[test]
    fn any_packet_can_be_read() {
        let whole = question(0, HOST, &[A, AAAA, ANY], INTERNET);
        assert!(asked(&whole, HOST).is_some());
        for length in 0..whole.len() {
            assert_eq!(asked(&whole[..length], HOST), None);
        }
        // Each byte in turn, changed to all it can be: pointers in circles, endless labels…
        for at in 0..whole.len() {
            for byte in 0..=255 {
                let mut packet = whole.clone();
                packet[at] = byte;
                let _ = asked(&packet, HOST);
            }
        }
        let mut circle = question(0, HOST, &[A], INTERNET);
        circle.truncate(12);
        circle.extend([0xC0, 12, 0, 1, 0, 1]);
        assert_eq!(asked(&circle, HOST), None);
    }
}
