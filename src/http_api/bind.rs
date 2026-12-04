//! `RAG_HTTP_BIND` parse + loopback gate (`RAG_HTTP_ALLOW_REMOTE`).
//!
//! The parser lives in [`crate::config`] (configuration validates the bind at
//! load time); this module keeps the transport-facing name and its tests.

pub use crate::config::parse_bind;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse_bind_with_allow_remote;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    #[test]
    fn parse_bind_empty_is_none() {
        assert_eq!(parse_bind("").unwrap(), None);
        assert_eq!(parse_bind("   ").unwrap(), None);
        assert_eq!(parse_bind("\t\n").unwrap(), None);
    }

    #[test]
    fn parse_bind_loopback_ipv4_ok_without_allow_remote() {
        let addr = parse_bind_with_allow_remote("127.0.0.1:7432", false)
            .unwrap()
            .expect("some");
        assert_eq!(addr.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(addr.port(), 7432);
        // Trim is applied; loopback never consults allow-remote.
        let addr = parse_bind_with_allow_remote("  127.0.0.1:80  ", false)
            .unwrap()
            .expect("some");
        assert_eq!(addr.port(), 80);
    }

    #[test]
    fn parse_bind_loopback_ipv6_ok() {
        let addr = parse_bind_with_allow_remote("[::1]:7432", false)
            .unwrap()
            .expect("some");
        assert_eq!(addr.ip(), IpAddr::V6(Ipv6Addr::LOCALHOST));
        assert_eq!(addr.port(), 7432);
    }

    #[test]
    fn parse_bind_invalid_address() {
        let err = parse_bind_with_allow_remote("not-a-socket-addr", false).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("invalid RAG_HTTP_BIND"), "{msg}");
        assert!(msg.contains("not-a-socket-addr"), "{msg}");
    }

    #[test]
    fn parse_bind_remote_denied_without_allow() {
        let err = parse_bind_with_allow_remote("0.0.0.0:7432", false).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("not loopback"), "{msg}");
        assert!(msg.contains("RAG_HTTP_ALLOW_REMOTE"), "{msg}");
    }

    #[test]
    fn parse_bind_remote_allowed_when_truthy() {
        for val in ["1", "true", "TRUE", "yes", "on", " Yes "] {
            let allow = crate::config::parse_env_truthy(val).unwrap_or(false);
            let addr = parse_bind_with_allow_remote("0.0.0.0:9000", allow)
                .unwrap_or_else(|e| panic!("allow={val:?}: {e}"))
                .expect("some");
            assert_eq!(addr.port(), 9000);
            assert!(!addr.ip().is_loopback());
        }
    }

    #[test]
    fn parse_bind_remote_denied_when_non_truthy() {
        for val in ["0", "false", "no", "off", "", "maybe"] {
            let allow = crate::config::parse_env_truthy(val).unwrap_or(false);
            let err = parse_bind_with_allow_remote("192.168.1.10:7432", allow).unwrap_err();
            let msg = err.to_string();
            assert!(msg.contains("not loopback"), "allow={val:?}: {msg}");
        }
    }
}
