//! Network access policy and loopback-only HTTP client selection.

use nexthrum_core::GotifyApplication;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NetworkPolicy {
    /// Normal desktop network access.
    Platform,
    /// Isolated smoke-test mode: no sockets at all.
    Disabled,
    /// Benchmark mode: direct 127.0.0.1 connections only, no proxy, no redirects.
    Loopback127,
}

impl NetworkPolicy {
    pub(crate) fn validate_server_url(self, server_url: &str) -> Result<(), String> {
        match self {
            Self::Platform => Ok(()),
            Self::Disabled => Err("Network access is disabled in isolated mode".to_string()),
            Self::Loopback127 => validate_loopback_url(server_url).map(|_| ()),
        }
    }
}

pub(crate) fn validate_loopback_url(server_url: &str) -> Result<Url, String> {
    let parsed =
        Url::parse(server_url.trim()).map_err(|_| "Invalid Gotify server URL".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Gotify server URL must use HTTP or HTTPS".to_string());
    }
    match parsed.host() {
        Some(url::Host::Ipv4(address)) if address == std::net::Ipv4Addr::LOCALHOST => {}
        _ => {
            return Err("Loopback mode only allows direct connections to 127.0.0.1".to_string());
        }
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Loopback mode does not allow URL credentials".to_string());
    }
    Ok(parsed)
}

/// Build an HTTP client that cannot use proxies or follow redirects.
fn loopback_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| format!("Failed to create loopback HTTP client: {error}"))
}

pub(crate) async fn test_connection(
    policy: NetworkPolicy,
    server_url: &str,
    client_token: &str,
) -> Result<String, String> {
    match policy {
        NetworkPolicy::Platform => nexthrum_gotify::test_connection(server_url, client_token)
            .await
            .map_err(|error| error.to_string()),
        NetworkPolicy::Disabled => Err("Network access is disabled in isolated mode".to_string()),
        NetworkPolicy::Loopback127 => {
            validate_loopback_url(server_url)?;
            let client = loopback_client()?;
            nexthrum_gotify::test_connection_with_client(server_url, client_token, &client)
                .await
                .map_err(|error| error.to_string())
        }
    }
}

pub(crate) async fn list_applications(
    policy: NetworkPolicy,
    server_url: &str,
    client_token: &str,
) -> Result<Vec<GotifyApplication>, String> {
    match policy {
        NetworkPolicy::Platform => nexthrum_gotify::list_applications(server_url, client_token)
            .await
            .map_err(|error| error.to_string()),
        NetworkPolicy::Disabled => Err("Network access is disabled in isolated mode".to_string()),
        NetworkPolicy::Loopback127 => {
            validate_loopback_url(server_url)?;
            let client = loopback_client()?;
            nexthrum_gotify::list_applications_with_client(server_url, client_token, &client)
                .await
                .map_err(|error| error.to_string())
        }
    }
}

pub(crate) async fn delete_all_messages(
    policy: NetworkPolicy,
    server_url: &str,
    client_token: &str,
) -> Result<(), String> {
    match policy {
        NetworkPolicy::Platform => nexthrum_gotify::delete_all_messages(server_url, client_token)
            .await
            .map_err(|error| error.to_string()),
        NetworkPolicy::Disabled => Err("Network access is disabled in isolated mode".to_string()),
        NetworkPolicy::Loopback127 => {
            validate_loopback_url(server_url)?;
            let client = loopback_client()?;
            nexthrum_gotify::delete_all_messages_with_client(server_url, client_token, &client)
                .await
                .map_err(|error| error.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{validate_loopback_url, NetworkPolicy};

    #[test]
    fn loopback_url_accepts_only_direct_127_0_0_1_http() {
        assert!(validate_loopback_url("http://127.0.0.1:8080").is_ok());
        assert!(validate_loopback_url("http://127.0.0.1:8080/gotify").is_ok());
        assert!(validate_loopback_url("https://127.0.0.1:8443").is_ok());

        for rejected in [
            "http://localhost:8080",
            "http://[::1]:8080",
            "http://example.test",
            "http://127.0.0.2:8080",
            "http://user:pass@127.0.0.1:8080",
            "http://127.0.0.1@example.test:8080",
            "file:///tmp/gotify",
            "ws://127.0.0.1:8080",
            "not a url",
        ] {
            assert!(
                validate_loopback_url(rejected).is_err(),
                "expected rejection: {rejected}"
            );
        }
    }

    #[test]
    fn disabled_policy_blocks_all_urls() {
        let error = NetworkPolicy::Disabled
            .validate_server_url("http://127.0.0.1:8080")
            .unwrap_err();
        assert!(error.contains("disabled"));
    }
}
