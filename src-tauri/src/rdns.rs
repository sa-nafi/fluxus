use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::CStr;
use std::mem::size_of;
use std::net::{IpAddr, SocketAddr};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const DEFAULT_CACHE_MAX_ENTRIES: usize = 1_000;
const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
const DEFAULT_MAX_LOOKUPS_PER_SEC: usize = 5;
const RATE_WINDOW: Duration = Duration::from_secs(1);
const WORKER_QUEUE_CAP: usize = 128;

#[derive(Debug, Clone)]
struct CacheEntry {
    hostname: Option<String>,
    expires_at: Instant,
}

/// Bounded TTL cache for opt-in reverse DNS results (including negative caching).
#[derive(Debug)]
pub struct RdnsCache {
    max_entries: usize,
    ttl: Duration,
    entries: HashMap<IpAddr, CacheEntry>,
    order: VecDeque<IpAddr>,
}

impl RdnsCache {
    /// Creates an [`RdnsCache`] with `max_entries` capacity and `ttl` entry lifetime.
    pub fn new(max_entries: usize, ttl: Duration) -> Self {
        Self {
            max_entries: max_entries.max(1),
            ttl,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    /// Returns `Some(cached_hostname_opt)` if `ip` has an unexpired entry at `now`.
    pub fn get(&mut self, ip: IpAddr, now: Instant) -> Option<Option<String>> {
        let expired = self
            .entries
            .get(&ip)
            .is_some_and(|entry| now >= entry.expires_at);
        if expired {
            self.entries.remove(&ip);
            return None;
        }
        self.entries.get(&ip).map(|entry| entry.hostname.clone())
    }

    /// Inserts `hostname` (`None` for negative cache) and evicts the oldest entry if full.
    pub fn insert(&mut self, ip: IpAddr, hostname: Option<String>, now: Instant) {
        if !self.entries.contains_key(&ip) {
            while self.entries.len() >= self.max_entries {
                if let Some(oldest) = self.order.pop_front() {
                    self.entries.remove(&oldest);
                } else {
                    break;
                }
            }
            self.order.push_back(ip);
        }
        self.entries.insert(
            ip,
            CacheEntry {
                hostname,
                expires_at: now + self.ttl,
            },
        );
    }

    /// Returns the number of currently stored cache entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when the cache has zero entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Sliding-window rate limiter capping DNS lookups per second.
#[derive(Debug)]
pub struct RdnsRateLimiter {
    max_per_sec: usize,
    timestamps: VecDeque<Instant>,
}

impl RdnsRateLimiter {
    /// Creates a rate limiter allowing at most `max_per_sec` lookups per 1-second window.
    pub fn new(max_per_sec: usize) -> Self {
        Self {
            max_per_sec: max_per_sec.max(1),
            timestamps: VecDeque::new(),
        }
    }

    /// Returns `true` and records a lookup token if under the per-second budget at `now`.
    pub fn allow(&mut self, now: Instant) -> bool {
        while let Some(&front) = self.timestamps.front() {
            if now.saturating_duration_since(front) >= RATE_WINDOW {
                self.timestamps.pop_front();
            } else {
                break;
            }
        }
        if self.timestamps.len() >= self.max_per_sec {
            return false;
        }
        self.timestamps.push_back(now);
        true
    }
}

#[derive(Debug)]
struct RdnsShared {
    cache: RdnsCache,
    limiter: RdnsRateLimiter,
    in_flight: HashSet<IpAddr>,
}

/// Non-blocking opt-in reverse DNS resolver backed by a bounded TTL cache, rate limiter,
/// and dedicated `getnameinfo` worker thread.
pub struct RdnsResolver {
    shared: Arc<Mutex<RdnsShared>>,
    tx: Mutex<Option<SyncSender<IpAddr>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for RdnsResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdnsResolver").finish()
    }
}

impl Default for RdnsResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl RdnsResolver {
    /// Spawns a background reverse-DNS worker thread using `libc::getnameinfo`.
    pub fn new() -> Self {
        let shared = Arc::new(Mutex::new(RdnsShared {
            cache: RdnsCache::new(DEFAULT_CACHE_MAX_ENTRIES, DEFAULT_CACHE_TTL),
            limiter: RdnsRateLimiter::new(DEFAULT_MAX_LOOKUPS_PER_SEC),
            in_flight: HashSet::new(),
        }));
        let (tx, rx) = mpsc::sync_channel::<IpAddr>(WORKER_QUEUE_CAP);
        let worker_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("fluxus-rdns".to_string())
            .spawn(move || {
                while let Ok(ip) = rx.recv() {
                    let hostname = resolve_ip_via_getnameinfo(ip);
                    if let Ok(mut guard) = worker_shared.lock() {
                        guard.in_flight.remove(&ip);
                        guard.cache.insert(ip, hostname, Instant::now());
                    }
                }
            })
            .ok();

        Self {
            shared,
            tx: Mutex::new(Some(tx)),
            thread: Mutex::new(thread),
        }
    }

    /// Returns a cached hostname if `enabled` is `true`; otherwise returns `None` immediately
    /// without queuing or sending any DNS queries.
    pub fn lookup(&self, ip: IpAddr, enabled: bool) -> Option<String> {
        if !enabled {
            return None;
        }
        let now = Instant::now();
        let should_enqueue = {
            let Ok(mut guard) = self.shared.lock() else {
                return None;
            };
            if let Some(cached) = guard.cache.get(ip, now) {
                return cached;
            }
            if guard.in_flight.contains(&ip) || !guard.limiter.allow(now) {
                false
            } else {
                guard.in_flight.insert(ip);
                true
            }
        };

        if should_enqueue {
            let sender = self
                .tx
                .lock()
                .ok()
                .and_then(|guard| guard.as_ref().cloned());
            if let Some(tx) = sender
                && tx.try_send(ip).is_err()
                && let Ok(mut guard) = self.shared.lock()
            {
                guard.in_flight.remove(&ip);
            }
        }
        None
    }
}

impl Drop for RdnsResolver {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.tx.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.thread.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
    }
}

fn resolve_ip_via_getnameinfo(ip: IpAddr) -> Option<String> {
    let sock = SocketAddr::new(ip, 0);
    let mut host_buf = [0 as libc::c_char; libc::NI_MAXHOST as usize];

    let rc = match sock {
        SocketAddr::V4(v4) => {
            let octets = v4.ip().octets();
            let raw = libc::sockaddr_in {
                sin_family: libc::AF_INET as libc::sa_family_t,
                sin_port: 0,
                sin_addr: libc::in_addr {
                    s_addr: u32::from_ne_bytes(octets),
                },
                sin_zero: [0; 8],
            };
            // Safety: valid sockaddr_in and host_buf of NI_MAXHOST bytes.
            unsafe {
                libc::getnameinfo(
                    (&raw const raw).cast::<libc::sockaddr>(),
                    size_of::<libc::sockaddr_in>() as libc::socklen_t,
                    host_buf.as_mut_ptr(),
                    host_buf.len() as libc::socklen_t,
                    std::ptr::null_mut(),
                    0,
                    libc::NI_NAMEREQD,
                )
            }
        }
        SocketAddr::V6(v6) => {
            let raw = libc::sockaddr_in6 {
                sin6_family: libc::AF_INET6 as libc::sa_family_t,
                sin6_port: 0,
                sin6_flowinfo: 0,
                sin6_addr: libc::in6_addr {
                    s6_addr: v6.ip().octets(),
                },
                sin6_scope_id: v6.scope_id(),
            };
            // Safety: valid sockaddr_in6 and host_buf of NI_MAXHOST bytes.
            unsafe {
                libc::getnameinfo(
                    (&raw const raw).cast::<libc::sockaddr>(),
                    size_of::<libc::sockaddr_in6>() as libc::socklen_t,
                    host_buf.as_mut_ptr(),
                    host_buf.len() as libc::socklen_t,
                    std::ptr::null_mut(),
                    0,
                    libc::NI_NAMEREQD,
                )
            }
        }
    };

    if rc != 0 {
        return None;
    }

    // Safety: getnameinfo NUL-terminates host_buf on success.
    let cstr = unsafe { CStr::from_ptr(host_buf.as_ptr()) };
    let host = cstr.to_str().ok()?.trim().to_string();
    if host.is_empty() { None } else { Some(host) }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    #[test]
    fn cache_evicts_oldest_and_expires_after_ttl() {
        let t0 = Instant::now();
        let mut cache = RdnsCache::new(2, Duration::from_secs(60));
        let ip1 = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
        let ip2 = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2));
        let ip3 = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 3));

        cache.insert(ip1, Some("one.example".into()), t0);
        cache.insert(ip2, None, t0); // negative cache
        assert_eq!(cache.len(), 2);
        assert_eq!(
            cache.get(ip1, t0 + Duration::from_secs(1)),
            Some(Some("one.example".into()))
        );
        assert_eq!(cache.get(ip2, t0 + Duration::from_secs(1)), Some(None));

        // Inserting 3rd evicts ip1 (oldest)
        cache.insert(ip3, Some("three.example".into()), t0);
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get(ip1, t0 + Duration::from_secs(1)), None);

        // TTL expiry
        assert_eq!(cache.get(ip2, t0 + Duration::from_secs(61)), None);
        assert_eq!(cache.get(ip3, t0 + Duration::from_secs(61)), None);
    }

    #[test]
    fn rate_limiter_caps_lookups_per_second_with_injected_clock() {
        let mut limiter = RdnsRateLimiter::new(5);
        let t0 = Instant::now();
        for _ in 0..5 {
            assert!(limiter.allow(t0));
        }
        assert!(!limiter.allow(t0 + Duration::from_millis(500)));
        assert!(limiter.allow(t0 + Duration::from_secs(1)));
    }

    #[test]
    fn resolver_is_noop_when_disabled() {
        let resolver = RdnsResolver::new();
        let ip = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10));
        assert_eq!(resolver.lookup(ip, false), None);
        let guard = resolver.shared.lock().expect("lock shared");
        assert!(guard.cache.is_empty());
        assert!(guard.in_flight.is_empty());
    }
}
