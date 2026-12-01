//! Pairing key: a random secret shown in the desktop QR code. Phones must present it to open
//! the WebSocket, so other devices on the network (or web pages) can't control the PC.

use std::path::{Path, PathBuf};
use std::sync::RwLock;
use tokio::sync::watch;

/// 16 hex chars = 64 random bits.
pub const KEY_HEX_LEN: usize = 16;

pub fn generate_key() -> String {
    let mut bytes = [0u8; KEY_HEX_LEN / 2];
    getrandom::fill(&mut bytes).expect("OS random number generator unavailable");
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Lowercase and drop separators, so "A1B2-C3D4" and "a1b2c3d4" compare equal.
pub fn normalize_key(s: &str) -> String {
    s.chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// "a1b2c3d4e5f60718" -> "a1b2-c3d4-e5f6-0718" (easier to read and type by hand).
pub fn format_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    chars
        .chunks(4)
        .map(|chunk| chunk.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-")
}

/// Constant-time comparison of normalized keys. An empty expected key never matches.
pub fn keys_match(expected: &str, candidate: &str) -> bool {
    let expected = normalize_key(expected);
    let candidate = normalize_key(candidate);
    if expected.is_empty() || expected.len() != candidate.len() {
        return false;
    }
    expected
        .bytes()
        .zip(candidate.bytes())
        .fold(0u8, |diff, (a, b)| diff | (a ^ b))
        == 0
}

/// Extract `key=<value>` from a URL query string.
pub fn key_from_query(query: Option<&str>) -> Option<String> {
    query?
        .split('&')
        .find_map(|pair| pair.strip_prefix("key="))
        .map(str::to_string)
}

/// Host part of a `Host` header value: "192.168.1.5:9001" -> "192.168.1.5", "[::1]:9001" -> "[::1]".
fn host_without_port(host: &str) -> &str {
    if host.starts_with('[') {
        match host.find(']') {
            Some(end) => &host[..=end],
            None => host,
        }
    } else {
        host.split(':').next().unwrap_or(host)
    }
}

/// Browsers always send `Origin` on WebSocket handshakes. Accept the remote page served by this
/// PC, or by another MouseRemote PC on the local network (a phone switching PCs), on one of
/// `allowed_ports` (our HTTP server, plus the Vite dev server in debug builds). Websites on the
/// internet are refused. Non-browser clients (no Origin) still need the key.
pub fn origin_allowed(origin: Option<&str>, host: Option<&str>, allowed_ports: &[u16]) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    let Some(host) = host else {
        return false;
    };
    let Some((origin_host, origin_port)) = parse_http_origin(origin) else {
        return false;
    };
    let same_host = origin_host.eq_ignore_ascii_case(host_without_port(host));
    (same_host || is_local_network_host(origin_host)) && allowed_ports.contains(&origin_port)
}

/// Private (RFC 1918), loopback and link-local addresses, plus `localhost` and `*.local` names.
pub fn is_local_network_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
            std::net::IpAddr::V6(v6) => v6.is_loopback(),
        };
    }
    let host = host.to_ascii_lowercase();
    host == "localhost" || host.ends_with(".local")
}

/// The origin to allow in the CORS header of `/api/hello`, if the page asking is a MouseRemote
/// remote served from the local network; None otherwise.
pub fn discovery_origin(origin: Option<&str>, allowed_ports: &[u16]) -> Option<String> {
    let origin = origin?;
    let (host, port) = parse_http_origin(origin)?;
    (is_local_network_host(host) && allowed_ports.contains(&port)).then(|| origin.to_string())
}

/// "http://192.168.0.5:9000" -> ("192.168.0.5", 9000). Anything else (https, no port, "null") -> None.
fn parse_http_origin(origin: &str) -> Option<(&str, u16)> {
    let (host, port) = origin.strip_prefix("http://")?.rsplit_once(':')?;
    Some((host, port.parse().ok()?))
}

fn is_valid_key(key: &str) -> bool {
    key.len() == KEY_HEX_LEN && key.chars().all(|c| c.is_ascii_hexdigit())
}

fn save_key(path: &Path, key: &str) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(path, key) {
        eprintln!("[Pairing] Could not save key to {}: {}", path.display(), e);
    }
}

pub struct PairingState {
    key: RwLock<String>,
    path: Option<PathBuf>,
    epoch: watch::Sender<u64>,
}

impl PairingState {
    /// Load the key saved at `path`, or generate and save a new one.
    pub fn load_or_create(path: Option<PathBuf>) -> Self {
        let saved = path
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|s| normalize_key(&s))
            .filter(|k| is_valid_key(k));
        let key = saved.unwrap_or_else(|| {
            let key = generate_key();
            if let Some(p) = &path {
                save_key(p, &key);
            }
            key
        });
        let (epoch, _) = watch::channel(0);
        Self {
            key: RwLock::new(key),
            path,
            epoch,
        }
    }

    pub fn key(&self) -> String {
        self.key.read().unwrap().clone()
    }

    pub fn verify(&self, candidate: &str) -> bool {
        keys_match(&self.key.read().unwrap(), candidate)
    }

    /// Replace the key (saving it) and notify subscribers so existing connections are dropped.
    pub fn regenerate(&self) -> String {
        let key = generate_key();
        if let Some(p) = &self.path {
            save_key(p, &key);
        }
        *self.key.write().unwrap() = key.clone();
        self.epoch.send_modify(|e| *e += 1);
        key
    }

    /// Changes whenever the key is regenerated.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.epoch.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_key_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mouseremote-test-{}-{}",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("nested").join("pairing_key")
    }

    #[test]
    fn generated_keys_are_16_lowercase_hex_chars_and_differ() {
        let a = generate_key();
        let b = generate_key();
        assert_eq!(a.len(), KEY_HEX_LEN);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_ne!(a, b);
    }

    #[test]
    fn normalize_lowercases_and_strips_separators() {
        assert_eq!(normalize_key(" A1B2-c3d4 E5F6-0718 "), "a1b2c3d4e5f60718");
    }

    #[test]
    fn format_groups_in_fours() {
        assert_eq!(format_key("a1b2c3d4e5f60718"), "a1b2-c3d4-e5f6-0718");
    }

    #[test]
    fn keys_match_accepts_formatted_and_uppercase_variants() {
        assert!(keys_match("a1b2c3d4e5f60718", "A1B2-C3D4-E5F6-0718"));
    }

    #[test]
    fn keys_match_rejects_wrong_short_and_empty_keys() {
        assert!(!keys_match("a1b2c3d4e5f60718", "a1b2c3d4e5f60719"));
        assert!(!keys_match("a1b2c3d4e5f60718", "a1b2c3d4"));
        assert!(!keys_match("a1b2c3d4e5f60718", ""));
        assert!(!keys_match("", ""));
    }

    #[test]
    fn key_from_query_finds_key_param() {
        assert_eq!(key_from_query(Some("key=abcd")), Some("abcd".into()));
        assert_eq!(key_from_query(Some("x=1&key=abcd&y=2")), Some("abcd".into()));
        assert_eq!(key_from_query(Some("x=1")), None);
        assert_eq!(key_from_query(Some("monkey=abcd")), None);
        assert_eq!(key_from_query(None), None);
    }

    #[test]
    fn origin_from_our_http_server_on_same_host_is_allowed() {
        let ports = [9000];
        assert!(origin_allowed(Some("http://192.168.1.5:9000"), Some("192.168.1.5:9001"), &ports));
        assert!(origin_allowed(Some("http://[::1]:9000"), Some("[::1]:9001"), &ports));
        assert!(origin_allowed(Some("http://MyPC.local:9000"), Some("mypc.local:9001"), &ports));
    }

    #[test]
    fn origin_from_other_sites_or_ports_is_rejected() {
        let ports = [9000];
        assert!(!origin_allowed(Some("https://evil.example"), Some("127.0.0.1:9001"), &ports));
        assert!(!origin_allowed(Some("http://evil.example:9000"), Some("127.0.0.1:9001"), &ports));
        assert!(!origin_allowed(Some("http://127.0.0.1:8080"), Some("127.0.0.1:9001"), &ports));
        assert!(!origin_allowed(Some("null"), Some("127.0.0.1:9001"), &ports));
        assert!(!origin_allowed(Some("http://127.0.0.1:9000"), None, &ports));
    }

    #[test]
    fn missing_origin_is_left_to_the_key_check() {
        assert!(origin_allowed(None, Some("127.0.0.1:9001"), &[9000]));
    }

    #[test]
    fn dev_server_port_is_allowed_only_when_listed() {
        let origin = Some("http://192.168.1.5:3001");
        let host = Some("192.168.1.5:9001");
        assert!(origin_allowed(origin, host, &[9000, 3001]));
        assert!(!origin_allowed(origin, host, &[9000]));
    }

    #[test]
    fn key_is_persisted_and_reloaded() {
        let path = temp_key_path("persist");
        let first = PairingState::load_or_create(Some(path.clone()));
        let saved = std::fs::read_to_string(&path).expect("key file written");
        assert_eq!(saved.trim(), first.key());

        let second = PairingState::load_or_create(Some(path));
        assert_eq!(first.key(), second.key());
    }

    #[test]
    fn corrupt_key_file_is_replaced() {
        let path = temp_key_path("corrupt");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not a key").unwrap();
        let state = PairingState::load_or_create(Some(path.clone()));
        assert_eq!(state.key().len(), KEY_HEX_LEN);
        assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), state.key());
    }

    #[test]
    fn verify_checks_against_current_key() {
        let state = PairingState::load_or_create(None);
        assert!(state.verify(&format_key(&state.key())));
        assert!(!state.verify("0000000000000000"));
    }

    #[test]
    fn regenerate_replaces_key_saves_it_and_notifies() {
        let path = temp_key_path("regen");
        let state = PairingState::load_or_create(Some(path.clone()));
        let old = state.key();
        let rx = state.subscribe();

        let new = state.regenerate();

        assert_ne!(old, new);
        assert_eq!(state.key(), new);
        assert!(!state.verify(&old));
        assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), new);
        assert!(rx.has_changed().unwrap());
    }
}

#[cfg(test)]
mod local_network_tests {
    use super::*;

    #[test]
    fn private_loopback_and_local_names_count_as_the_local_network() {
        for host in ["192.168.0.155", "10.0.0.7", "172.16.4.2", "172.31.255.1", "127.0.0.1",
                     "169.254.10.3", "localhost", "MyPC.local", "[::1]"] {
            assert!(is_local_network_host(host), "{host}");
        }
    }

    #[test]
    fn public_hosts_do_not() {
        for host in ["8.8.8.8", "172.32.0.1", "evil.example", "192.169.0.1", "mouseremote.vercel.app"] {
            assert!(!is_local_network_host(host), "{host}");
        }
    }

    #[test]
    fn a_remote_page_from_another_pc_on_the_network_may_connect() {
        // The phone's page came from PC A; it switches to PC B.
        assert!(origin_allowed(Some("http://192.168.0.20:9000"), Some("192.168.0.155:9001"), &[9000]));
    }

    #[test]
    fn websites_still_cannot_connect() {
        assert!(!origin_allowed(Some("http://evil.example:9000"), Some("192.168.0.155:9001"), &[9000]));
        assert!(!origin_allowed(Some("https://mouseremote.vercel.app"), Some("192.168.0.155:9001"), &[9000]));
        assert!(!origin_allowed(Some("http://192.168.0.20:8080"), Some("192.168.0.155:9001"), &[9000]));
    }

    #[test]
    fn hello_is_readable_by_remote_pages_on_the_network_only() {
        assert_eq!(discovery_origin(Some("http://192.168.0.20:9000"), &[9000]).as_deref(), Some("http://192.168.0.20:9000"));
        assert_eq!(discovery_origin(Some("https://evil.example"), &[9000]), None);
        assert_eq!(discovery_origin(Some("http://192.168.0.20:8080"), &[9000]), None);
        assert_eq!(discovery_origin(None, &[9000]), None, "same-origin requests need no CORS header");
    }
}
