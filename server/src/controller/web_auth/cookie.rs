use axum::http::{HeaderValue, Uri};
use std::net::IpAddr;
const COOKIE_PRODUCTION: &str = "__Secure-cyder_session";
const COOKIE_DEVELOPMENT: &str = "cyder_session_dev";
pub(super) const PATH: &str = "/api/auth";
const REFRESH_ABSOLUTE_SEC: u64 = 30 * 24 * 3600;

pub(super) fn policy(browser_origin: Option<&str>) -> (&'static str, bool) {
    let secure = browser_origin
        .and_then(|origin| origin.parse::<Uri>().ok())
        .and_then(|uri| uri.host().map(str::to_owned))
        .is_some_and(|host| !is_loopback_host(&host));
    (
        if secure {
            COOKIE_PRODUCTION
        } else {
            COOKIE_DEVELOPMENT
        },
        secure,
    )
}

pub(super) fn is_loopback_host(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']);
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

pub(super) fn header(browser_origin: Option<&str>, value: Option<&str>) -> HeaderValue {
    let (name, secure) = policy(browser_origin);
    let secure_suffix = if secure { "; Secure" } else { "" };
    let cookie = match value {
        Some(value) => format!(
            "{name}={value}; Path={PATH}; Max-Age={REFRESH_ABSOLUTE_SEC}; HttpOnly; SameSite=Strict{secure_suffix}"
        ),
        None => {
            format!("{name}=; Path={PATH}; Max-Age=0; HttpOnly; SameSite=Strict{secure_suffix}")
        }
    };
    HeaderValue::from_str(&cookie).expect("generated cookie must be header-safe")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn production_cookie_and_deletion_keep_name_path_security_and_fixed_lifetime() {
        let origin = Some("https://admin.example.com");
        assert_eq!(policy(origin), ("__Secure-cyder_session", true));
        assert_eq!(
            header(origin, Some("mediator-token")).to_str().unwrap(),
            "__Secure-cyder_session=mediator-token; Path=/api/auth; Max-Age=2592000; HttpOnly; SameSite=Strict; Secure"
        );
        assert_eq!(
            header(origin, None).to_str().unwrap(),
            "__Secure-cyder_session=; Path=/api/auth; Max-Age=0; HttpOnly; SameSite=Strict; Secure"
        );
    }
    #[test]
    fn loopback_cookie_keeps_the_same_attributes_without_secure_prefix() {
        for origin in [
            None,
            Some("http://localhost:3000"),
            Some("http://127.0.0.1:29528"),
            Some("http://[::1]:3000"),
        ] {
            assert_eq!(policy(origin), ("cyder_session_dev", false));
            assert_eq!(
                header(origin, None).to_str().unwrap(),
                "cyder_session_dev=; Path=/api/auth; Max-Age=0; HttpOnly; SameSite=Strict"
            );
        }
        assert_eq!(
            policy(Some("https://localhost.example.com")),
            ("__Secure-cyder_session", true)
        );
    }
}
