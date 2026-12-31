//! What one address may do, and all of them together: no phone, and nothing else on the network,
//! can keep DeezRust busy.
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Open connections, in all and for one address. A browser opens six to load the page, and keeps
/// them a few seconds.
const CONNECTIONS: usize = 128;
const CONNECTIONS_EACH: usize = 32;
/// Connections and requests of one address: at once (the page is about 25 files), then per second.
const BURST: f64 = 200.0;
const PER_SECOND: f64 = 10.0;
/// Failed proofs of one address before it has to wait.
const FAILURES: u32 = 8;
const PENALTY: Duration = Duration::from_secs(60);

/// Refills at a steady rate; each thing done takes one.
#[derive(Debug)]
pub struct Bucket {
    left: f64,
    size: f64,
    per_second: f64,
    at: Instant,
}

impl Bucket {
    pub fn new(size: f64, per_second: f64, now: Instant) -> Self {
        Self {
            left: size,
            size,
            per_second,
            at: now,
        }
    }

    pub fn take(&mut self, now: Instant) -> bool {
        let since = now.saturating_duration_since(self.at).as_secs_f64();
        self.left = (self.left + since * self.per_second).min(self.size);
        self.at = now;
        if self.left < 1.0 {
            return false;
        }
        self.left -= 1.0;
        true
    }
}

struct Peer {
    open: usize,
    bucket: Bucket,
    failures: u32,
    last_failure: Instant,
}

#[derive(Default)]
pub struct Limits {
    peers: Mutex<HashMap<IpAddr, Peer>>,
}

/// An open connection; dropping it makes room for another.
pub struct Slot {
    limits: Arc<Limits>,
    ip: IpAddr,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(peer) = self.limits.peers().get_mut(&self.ip) {
            peer.open -= 1;
        }
    }
}

impl Limits {
    fn peers(&self) -> MutexGuard<'_, HashMap<IpAddr, Peer>> {
        self.peers.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Room for one more connection of `ip`, if it may have it.
    pub fn connect(self: &Arc<Self>, ip: IpAddr, now: Instant) -> Option<Slot> {
        let mut peers = self.peers();
        // The ones with nothing left to remember.
        peers.retain(|_, p| p.open > 0 || now.duration_since(p.bucket.at) < PENALTY);
        if peers.values().map(|p| p.open).sum::<usize>() >= CONNECTIONS {
            return None;
        }
        let peer = peers.entry(ip).or_insert_with(|| Peer {
            open: 0,
            bucket: Bucket::new(BURST, PER_SECOND, now),
            failures: 0,
            last_failure: now,
        });
        if peer.open >= CONNECTIONS_EACH || !peer.bucket.take(now) {
            return None;
        }
        peer.open += 1;
        Some(Slot {
            limits: self.clone(),
            ip,
        })
    }

    /// Whether `ip`, which is connected, may ask for one more thing.
    pub fn request(&self, ip: IpAddr, now: Instant) -> bool {
        let mut peers = self.peers();
        peers.get_mut(&ip).is_none_or(|peer| peer.bucket.take(now))
    }

    /// Whether `ip` may try to prove who it is.
    pub fn may_try(&self, ip: IpAddr, now: Instant) -> bool {
        let mut peers = self.peers();
        let Some(peer) = peers.get_mut(&ip) else {
            return true;
        };
        if now.duration_since(peer.last_failure) >= PENALTY {
            peer.failures = 0;
        }
        peer.failures < FAILURES
    }

    pub fn failed(&self, ip: IpAddr, now: Instant) {
        if let Some(peer) = self.peers().get_mut(&ip) {
            peer.failures += 1;
            peer.last_failure = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 30));
    const OTHER: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 31));

    #[test]
    fn a_bucket_refills() {
        let now = Instant::now();
        let mut bucket = Bucket::new(2.0, 1.0, now);
        assert!(bucket.take(now) && bucket.take(now) && !bucket.take(now));
        let later = now + Duration::from_secs(1);
        assert!(bucket.take(later) && !bucket.take(later));
        let much_later = now + Duration::from_secs(100);
        assert!(bucket.take(much_later) && bucket.take(much_later) && !bucket.take(much_later));
    }

    #[test]
    fn one_address_does_not_take_all_the_room() {
        let limits = Arc::new(Limits::default());
        let now = Instant::now();
        let connect = |ip| limits.connect(ip, now);
        let slots: Vec<_> = std::iter::from_fn(|| connect(PHONE)).collect();
        assert_eq!(slots.len(), CONNECTIONS_EACH);
        assert!(connect(OTHER).is_some());
        drop(slots);
        assert!(connect(PHONE).is_some());
        // Without end, one after the other.
        let count = std::iter::from_fn(|| connect(PHONE)).take(1000).count();
        assert!(count < BURST as usize);
        assert!(!limits.request(PHONE, now) && limits.request(OTHER, now));
        assert!(limits.request(PHONE, now + Duration::from_secs(1)));
    }

    #[test]
    fn all_the_room_is_bounded() {
        let limits = Arc::new(Limits::default());
        let now = Instant::now();
        let addresses = (0..=255).map(|n| IpAddr::from([10, 0, 0, n]));
        let slots: Vec<_> = addresses.filter_map(|ip| limits.connect(ip, now)).collect();
        assert_eq!(slots.len(), CONNECTIONS);
        drop(slots);
        let later = now + PENALTY;
        assert!(limits.connect(PHONE, later).is_some());
        assert_eq!(limits.peers().len(), 1, "the others are forgotten");
    }

    #[test]
    fn wrong_proofs_are_throttled() {
        let limits = Arc::new(Limits::default());
        let now = Instant::now();
        let _slots = (limits.connect(PHONE, now), limits.connect(OTHER, now));
        for _ in 0..FAILURES {
            assert!(limits.may_try(PHONE, now));
            limits.failed(PHONE, now);
        }
        assert!(!limits.may_try(PHONE, now));
        assert!(limits.may_try(OTHER, now));
        assert!(limits.may_try(PHONE, now + PENALTY));
    }
}
