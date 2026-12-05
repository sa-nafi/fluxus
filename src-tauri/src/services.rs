use std::collections::HashMap;
use std::fs;
use std::sync::OnceLock;

static ETC_SERVICES: OnceLock<HashMap<u16, String>> = OnceLock::new();

/// Looks up a well-known TCP service name (embedded table first, `/etc/services` fallback).
///
/// Pure in-memory lookup; performs no network requests.
pub fn lookup_tcp_service(port: u16) -> Option<String> {
    if let Some(name) = well_known_tcp_service(port) {
        return Some(name.to_string());
    }
    etc_services_map().get(&port).cloned()
}

fn well_known_tcp_service(port: u16) -> Option<&'static str> {
    match port {
        20 => Some("ftp-data"),
        21 => Some("ftp"),
        22 => Some("ssh"),
        23 => Some("telnet"),
        25 => Some("smtp"),
        53 => Some("domain"),
        80 => Some("http"),
        110 => Some("pop3"),
        143 => Some("imap"),
        443 => Some("https"),
        465 => Some("smtps"),
        587 => Some("submission"),
        631 => Some("ipp"),
        853 => Some("domain-s"),
        993 => Some("imaps"),
        995 => Some("pop3s"),
        1080 => Some("socks"),
        1433 => Some("ms-sql-s"),
        1521 => Some("oracle"),
        3306 => Some("mysql"),
        3389 => Some("ms-wbt-server"),
        5222 => Some("xmpp-client"),
        5432 => Some("postgresql"),
        5900 => Some("vnc"),
        6379 => Some("redis"),
        8080 => Some("http-alt"),
        8443 => Some("https-alt"),
        9090 => Some("prometheus"),
        27017 => Some("mongodb"),
        _ => None,
    }
}

fn etc_services_map() -> &'static HashMap<u16, String> {
    ETC_SERVICES.get_or_init(|| match fs::read_to_string("/etc/services") {
        Ok(raw) => parse_etc_services(&raw),
        Err(_) => HashMap::new(),
    })
}

/// Parses `/etc/services` content into a `port -> TCP service name` map.
pub fn parse_etc_services(raw: &str) -> HashMap<u16, String> {
    let mut map = HashMap::new();
    for line in raw.lines() {
        let content = line.split('#').next().unwrap_or("").trim();
        if content.is_empty() {
            continue;
        }
        let mut parts = content.split_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        let Some(port_proto) = parts.next() else {
            continue;
        };
        let Some((port_str, proto)) = port_proto.split_once('/') else {
            continue;
        };
        if !proto.eq_ignore_ascii_case("tcp") {
            continue;
        }
        if let Ok(port) = port_str.parse::<u16>() {
            map.entry(port).or_insert_with(|| name.to_string());
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_embedded_well_known_ports() {
        assert_eq!(lookup_tcp_service(443).as_deref(), Some("https"));
        assert_eq!(lookup_tcp_service(80).as_deref(), Some("http"));
        assert_eq!(lookup_tcp_service(22).as_deref(), Some("ssh"));
        assert_eq!(lookup_tcp_service(5432).as_deref(), Some("postgresql"));
    }

    #[test]
    fn parses_etc_services_tcp_entries_and_skips_udp_and_comments() {
        let fixture = "\
# comment
ssh             22/tcp
domain          53/udp
git             9418/tcp   # Git pack transfer
custom-app      18080/tcp  alias1
";
        let parsed = parse_etc_services(fixture);
        assert_eq!(parsed.get(&22).map(String::as_str), Some("ssh"));
        assert_eq!(parsed.get(&53), None);
        assert_eq!(parsed.get(&9418).map(String::as_str), Some("git"));
        assert_eq!(parsed.get(&18080).map(String::as_str), Some("custom-app"));
    }
}
