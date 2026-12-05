use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use anyhow::Context;

/// Fallback interface label when a socket's local address does not match any active interface.
pub const UNKNOWN_INTERFACE: &str = "unknown";

/// Single IP address assignment observed on a local network interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceAddress {
    /// Interface name (for example, `"eth0"`, `"wlan0"`, `"tun0"`).
    pub interface: String,
    /// Assigned IPv4 or IPv6 address.
    pub ip: IpAddr,
    /// IPv6 scope identifier (`sin6_scope_id`, non-zero for link-local `fe80::/10` addresses).
    pub scope_id: u32,
}

/// Maps socket local IP addresses (and IPv6 `scope_id`) to their owning network interface name.
///
/// Note: Local-address matching is an approximation. VPN/tunnel sockets match the tunnel interface
/// rather than the underlying physical NIC, multi-homed policy routing can egress via another NIC,
/// and unmatched or ambiguous addresses resolve to [`UNKNOWN_INTERFACE`] (`"unknown"`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IfAddrMap {
    scoped_v6: HashMap<(Ipv6Addr, u32), String>,
    /// `Some(iface)` when unique across interfaces; `None` when the same IP appears on >1 NIC.
    unscoped: HashMap<IpAddr, Option<String>>,
}

impl IfAddrMap {
    /// Builds an [`IfAddrMap`] from explicit [`InterfaceAddress`] entries.
    pub fn from_entries(entries: impl IntoIterator<Item = InterfaceAddress>) -> Self {
        let mut scoped_v6 = HashMap::new();
        let mut unscoped: HashMap<IpAddr, Option<String>> = HashMap::new();

        for entry in entries {
            if entry.interface.is_empty() {
                continue;
            }
            if let IpAddr::V6(v6) = entry.ip
                && entry.scope_id != 0
            {
                scoped_v6.insert((v6, entry.scope_id), entry.interface.clone());
            }

            unscoped
                .entry(entry.ip)
                .and_modify(|existing| {
                    if existing.as_deref() != Some(entry.interface.as_str()) {
                        *existing = None;
                    }
                })
                .or_insert_with(|| Some(entry.interface));
        }

        Self {
            scoped_v6,
            unscoped,
        }
    }

    /// Returns the number of distinct scoped/unscoped IP entries indexed.
    pub fn len(&self) -> usize {
        self.unscoped.len().max(self.scoped_v6.len())
    }

    /// Returns `true` if no interface addresses are indexed.
    pub fn is_empty(&self) -> bool {
        self.unscoped.is_empty() && self.scoped_v6.is_empty()
    }

    /// Resolves a socket's `local` address to an interface name, or [`UNKNOWN_INTERFACE`].
    pub fn resolve_local(&self, local: SocketAddr) -> &str {
        match local {
            SocketAddr::V4(v4) => self.resolve_unscoped(IpAddr::V4(*v4.ip())),
            SocketAddr::V6(v6) => {
                if let Some(mapped_v4) = v6.ip().to_ipv4_mapped() {
                    return self.resolve_unscoped(IpAddr::V4(mapped_v4));
                }
                if v6.scope_id() != 0 {
                    if let Some(iface) = self.scoped_v6.get(&(*v6.ip(), v6.scope_id())) {
                        return iface.as_str();
                    }
                    // A non-zero scope_id that does not match any indexed (ip, scope_id) must not
                    // be guessed against another interface's address.
                    if v6.ip().is_unicast_link_local() {
                        return UNKNOWN_INTERFACE;
                    }
                }
                self.resolve_unscoped(IpAddr::V6(*v6.ip()))
            }
        }
    }

    fn resolve_unscoped(&self, ip: IpAddr) -> &str {
        self.unscoped
            .get(&ip)
            .and_then(|opt| opt.as_deref())
            .unwrap_or(UNKNOWN_INTERFACE)
    }
}

struct IfAddrsGuard(*mut libc::ifaddrs);

impl Drop for IfAddrsGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // Safety: `self.0` was allocated by `libc::getifaddrs` and has not been freed yet.
            unsafe {
                libc::freeifaddrs(self.0);
            }
        }
    }
}

/// Enumerates all IPv4 and IPv6 addresses currently assigned to Linux network interfaces via
/// `libc::getifaddrs`.
pub fn read_ifaddrs() -> anyhow::Result<IfAddrMap> {
    let entries = read_ifaddr_entries()?;
    Ok(IfAddrMap::from_entries(entries))
}

/// Returns the raw list of [`InterfaceAddress`] records from `libc::getifaddrs`.
pub fn read_ifaddr_entries() -> anyhow::Result<Vec<InterfaceAddress>> {
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // Safety: `head` is a valid out-pointer for `getifaddrs`; freed unconditionally by `IfAddrsGuard`.
    let rc = unsafe { libc::getifaddrs(&mut head) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error()).context("getifaddrs failed");
    }
    let _guard = IfAddrsGuard(head);

    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let mut cur = head;

    while !cur.is_null() {
        // Safety: `cur` is a non-null node in the linked list returned by `getifaddrs`.
        let node = unsafe { &*cur };
        cur = node.ifa_next;

        if node.ifa_name.is_null() || node.ifa_addr.is_null() {
            continue;
        }

        // Safety: `ifa_name` is a NUL-terminated C string when non-null.
        let iface = unsafe { CStr::from_ptr(node.ifa_name) }
            .to_string_lossy()
            .into_owned();
        if iface.is_empty() {
            continue;
        }

        // Safety: `ifa_addr` points to a valid `sockaddr` header.
        let family = unsafe { i32::from((*node.ifa_addr).sa_family) };
        match family {
            libc::AF_INET => {
                // Safety: `sa_family == AF_INET` guarantees `ifa_addr` is a `sockaddr_in`.
                let sin = unsafe { &*(node.ifa_addr.cast::<libc::sockaddr_in>()) };
                let ip = IpAddr::V4(Ipv4Addr::from(sin.sin_addr.s_addr.to_ne_bytes()));
                if seen.insert((iface.clone(), ip, 0)) {
                    entries.push(InterfaceAddress {
                        interface: iface,
                        ip,
                        scope_id: 0,
                    });
                }
            }
            libc::AF_INET6 => {
                // Safety: `sa_family == AF_INET6` guarantees `ifa_addr` is a `sockaddr_in6`.
                let sin6 = unsafe { &*(node.ifa_addr.cast::<libc::sockaddr_in6>()) };
                let ip = IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr));
                let scope_id = sin6.sin6_scope_id;
                if seen.insert((iface.clone(), ip, scope_id)) {
                    entries.push(InterfaceAddress {
                        interface: iface,
                        ip,
                        scope_id,
                    });
                }
            }
            _ => {}
        }
    }

    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{SocketAddrV4, SocketAddrV6};

    fn entry(interface: &str, ip: IpAddr, scope_id: u32) -> InterfaceAddress {
        InterfaceAddress {
            interface: interface.to_string(),
            ip,
            scope_id,
        }
    }

    #[test]
    fn resolves_ipv4_ipv6_link_local_and_ipv4_mapped_addresses() {
        let link_local = Ipv6Addr::new(0xfe80, 0, 0, 0, 0x1, 0x2, 0x3, 0x4);
        let global_v6 = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0x10);
        let lan_v4 = Ipv4Addr::new(192, 168, 1, 50);
        let vpn_v4 = Ipv4Addr::new(10, 8, 0, 2);

        let map = IfAddrMap::from_entries([
            entry("wlan0", IpAddr::V4(lan_v4), 0),
            entry("wlan0", IpAddr::V6(global_v6), 0),
            entry("wlan0", IpAddr::V6(link_local), 3),
            entry("tun0", IpAddr::V4(vpn_v4), 0),
        ]);

        assert_eq!(
            map.resolve_local(SocketAddr::V4(SocketAddrV4::new(lan_v4, 41234))),
            "wlan0"
        );
        assert_eq!(
            map.resolve_local(SocketAddr::V4(SocketAddrV4::new(vpn_v4, 51234))),
            "tun0"
        );
        assert_eq!(
            map.resolve_local(SocketAddr::V6(SocketAddrV6::new(global_v6, 443, 0, 0))),
            "wlan0"
        );
        // Link-local with matching scope_id
        assert_eq!(
            map.resolve_local(SocketAddr::V6(SocketAddrV6::new(link_local, 8080, 0, 3))),
            "wlan0"
        );
        // Link-local with mismatched scope_id must not guess
        assert_eq!(
            map.resolve_local(SocketAddr::V6(SocketAddrV6::new(link_local, 8080, 0, 9))),
            UNKNOWN_INTERFACE
        );
        // IPv4-mapped IPv6 socket resolves to IPv4 owner
        assert_eq!(
            map.resolve_local(SocketAddr::V6(SocketAddrV6::new(
                lan_v4.to_ipv6_mapped(),
                50000,
                0,
                0
            ))),
            "wlan0"
        );
        // Unmatched address returns "unknown"
        assert_eq!(
            map.resolve_local(SocketAddr::V4(SocketAddrV4::new(
                Ipv4Addr::new(172, 16, 99, 1),
                1234
            ))),
            UNKNOWN_INTERFACE
        );
    }

    #[test]
    fn disambiguates_duplicate_link_local_by_scope_and_handles_refresh_changes() {
        let shared_ll = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);

        let initial = IfAddrMap::from_entries([
            entry("eth0", IpAddr::V6(shared_ll), 2),
            entry("wlan0", IpAddr::V6(shared_ll), 3),
            entry("eth0", IpAddr::V4(Ipv4Addr::new(192, 168, 10, 5)), 0),
        ]);

        assert_eq!(
            initial.resolve_local(SocketAddr::V6(SocketAddrV6::new(shared_ll, 443, 0, 2))),
            "eth0"
        );
        assert_eq!(
            initial.resolve_local(SocketAddr::V6(SocketAddrV6::new(shared_ll, 443, 0, 3))),
            "wlan0"
        );
        // Same link-local IP on 2 interfaces with scope_id == 0 is ambiguous -> "unknown"
        assert_eq!(
            initial.resolve_local(SocketAddr::V6(SocketAddrV6::new(shared_ll, 443, 0, 0))),
            UNKNOWN_INTERFACE
        );

        // Simulate address removal (eth0 IPv4 removed) and addition (wg0 added) on refresh
        let refreshed = IfAddrMap::from_entries([
            entry("wlan0", IpAddr::V6(shared_ll), 3),
            entry("wg0", IpAddr::V4(Ipv4Addr::new(10, 66, 66, 2)), 0),
        ]);

        assert_eq!(
            refreshed.resolve_local(SocketAddr::V4(SocketAddrV4::new(
                Ipv4Addr::new(192, 168, 10, 5),
                443
            ))),
            UNKNOWN_INTERFACE
        );
        assert_eq!(
            refreshed.resolve_local(SocketAddr::V4(SocketAddrV4::new(
                Ipv4Addr::new(10, 66, 66, 2),
                443
            ))),
            "wg0"
        );
        // Now unique link-local resolves even if scope_id == 0
        assert_eq!(
            refreshed.resolve_local(SocketAddr::V6(SocketAddrV6::new(shared_ll, 443, 0, 0))),
            "wlan0"
        );
    }

    #[test]
    fn reads_host_loopback_via_getifaddrs() {
        let map = read_ifaddrs().expect("getifaddrs should succeed on Linux");
        let lo_v4 = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 80));
        assert_eq!(map.resolve_local(lo_v4), "lo");
    }
}
