//! HTTP fetches for registry lookups, catalog search, release metadata,
//! and the icon fallback.
//!
//! Requests go through a shared in-process ureq agent: connections are
//! pooled per host (no process spawn and no fresh TLS handshake per
//! request), redirects are followed, and gzip responses are decompressed.
//! When ureq hits a transport error (or a body larger than the in-memory
//! cap), the fetch falls back to the bundled `curl.exe`, which also
//! honours proxy environments ureq might not. Both paths return bodies
//! regardless of HTTP status, matching the historical curl behaviour,
//! except [`curl_bytes`], which fails on error status like `curl -f`.

use super::command;
use std::sync::OnceLock;
use std::time::Duration;

/// User-Agent for registry HTTP lookups. crates.io rejects requests
/// without a descriptive agent; other registries accept it too.
pub fn user_agent() -> String {
    format!(
        "pergo/{} (+https://github.com/Double77x/pergo)",
        env!("CARGO_PKG_VERSION")
    )
}

/// Largest response body accepted in memory through ureq. Larger bodies
/// go through the curl fallback, which has no cap.
const TEXT_BODY_LIMIT: u64 = 64 * 1024 * 1024;

/// Largest icon response accepted, matching the curl `--max-filesize`.
const BYTES_BODY_LIMIT: u64 = 4_194_304;

static TEXT_AGENT: OnceLock<ureq::Agent> = OnceLock::new();
static BYTES_AGENT: OnceLock<ureq::Agent> = OnceLock::new();

fn text_agent() -> &'static ureq::Agent {
    TEXT_AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .http_status_as_error(false)
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .build(),
            )
            .max_idle_connections_per_host(4)
            .build()
            .into()
    })
}

fn bytes_agent() -> &'static ureq::Agent {
    BYTES_AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(8)))
            .timeout_connect(Some(Duration::from_secs(4)))
            .http_status_as_error(false)
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .build(),
            )
            .build()
            .into()
    })
}

/// GET `url` through `agent`, returning the status and decoded body.
/// `None` on any transport or body-read error (including exceeding
/// `limit`), which callers treat as "fall back to curl".
fn ureq_get(
    agent: &ureq::Agent,
    url: &str,
    user_agent: &str,
    limit: u64,
) -> Option<(u16, Vec<u8>)> {
    let mut response = agent
        .get(url)
        .header("User-Agent", user_agent)
        .call()
        .ok()?;
    let status = response.status().as_u16();
    let bytes = response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .ok()?;
    Some((status, bytes))
}

/// Fetch a URL's body, or `None` when both ureq and curl fail.
pub fn curl_text(url: &str) -> Option<String> {
    if let Some((_, bytes)) = ureq_get(text_agent(), url, &user_agent(), TEXT_BODY_LIMIT) {
        return Some(String::from_utf8_lossy(&bytes).into_owned());
    }
    curl_text_curl(url)
}

/// Fetch a URL and parse the body as JSON.
pub fn curl_json(url: &str) -> Option<serde_json::Value> {
    serde_json::from_str(&curl_text(url)?).ok()
}

/// POST `body` to `url` as JSON with extra `headers`, parsing the response
/// as JSON. Used by the VS Code Marketplace gallery query, which has no GET
/// equivalent. Falls back to `curl.exe` when ureq fails, like [`curl_text`].
pub fn post_json(url: &str, body: &str, headers: &[(&str, &str)]) -> Option<serde_json::Value> {
    let mut request = text_agent()
        .post(url)
        .header("User-Agent", user_agent())
        .header("Content-Type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    if let Ok(mut response) = request.send(body.as_bytes())
        && let Ok(bytes) = response
            .body_mut()
            .with_config()
            .limit(TEXT_BODY_LIMIT)
            .read_to_vec()
        && let Ok(value) = serde_json::from_slice(&bytes)
    {
        return Some(value);
    }
    post_json_curl(url, body, headers)
}

fn post_json_curl(url: &str, body: &str, headers: &[(&str, &str)]) -> Option<serde_json::Value> {
    let mut cmd = command("curl.exe");
    cmd.args([
        "-s",
        "-L",
        "--compressed",
        "--max-time",
        "15",
        "-X",
        "POST",
        "-H",
        &format!("User-Agent: {}", user_agent()),
        "-H",
        "Content-Type: application/json",
    ]);
    for (name, value) in headers {
        cmd.arg("-H").arg(format!("{name}: {value}"));
    }
    let out = cmd.arg("--data-binary").arg(body).arg(url).output().ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

/// Fetch a URL with its HTTP status code. Used by search endpoints that
/// report failures in the status line instead of the body.
pub fn curl_fetch(url: &str) -> Result<(u16, String), String> {
    match ureq_get(text_agent(), url, &user_agent(), TEXT_BODY_LIMIT) {
        Some((code, bytes)) => Ok((code, String::from_utf8_lossy(&bytes).into_owned())),
        None => curl_fetch_curl(url),
    }
}

/// Fetch a URL's raw bytes (package website icons). Short timeouts and a
/// size cap keep a slow or huge response off the icon worker threads.
pub fn curl_bytes(url: &str) -> Option<Vec<u8>> {
    if let Some((status, bytes)) = ureq_get(bytes_agent(), url, "pergo", BYTES_BODY_LIMIT) {
        return if (200..300).contains(&status) && !bytes.is_empty() {
            Some(bytes)
        } else {
            None
        };
    }
    curl_bytes_curl(url)
}

fn curl_text_curl(url: &str) -> Option<String> {
    let out = command("curl.exe")
        .args(["-s", "-L", "--compressed", "--max-time", "15", "-H"])
        .arg(format!("User-Agent: {}", user_agent()))
        .arg(url)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn curl_fetch_curl(url: &str) -> Result<(u16, String), String> {
    let out = command("curl.exe")
        .args([
            "-s",
            "-L",
            "--compressed",
            "--max-time",
            "15",
            "-H",
            &format!("User-Agent: {}", user_agent()),
            "-w",
            "\n%{http_code}",
            url,
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("curl exited with {}", out.status));
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let Some((body, code)) = text.rsplit_once('\n') else {
        return Err("empty HTTP response".to_string());
    };
    let code = code.trim().parse::<u16>().map_err(|e| e.to_string())?;
    Ok((code, body.to_string()))
}

fn curl_bytes_curl(url: &str) -> Option<Vec<u8>> {
    let out = command("curl.exe")
        .args([
            "-fsSL",
            "--connect-timeout",
            "4",
            "--max-time",
            "8",
            "--max-filesize",
            "4194304",
            "-A",
            "pergo",
            url,
        ])
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    Some(out.stdout)
}

#[cfg(test)]
mod tests {
    use super::{curl_bytes, curl_fetch, curl_json};

    /// Live-network smoke test for the ureq path. Ignored by default
    /// because it needs the network; run with `cargo test -- --ignored`.
    #[test]
    #[ignore = "needs network"]
    fn ureq_fetch_reaches_the_registry() {
        let Some(value) = curl_json("https://crates.io/api/v1/crates/serde") else {
            panic!("serde crate JSON did not load");
        };
        assert_eq!(
            value
                .get("crate")
                .and_then(|krate| krate.get("name"))
                .and_then(|name| name.as_str()),
            Some("serde")
        );
        // An HTTP error status is a result, not a transport failure, so
        // the fallback curl is not involved and the code comes back.
        let missing = curl_fetch("https://crates.io/api/v1/crates/pergo-nonexistent-pkg-xyz");
        assert_eq!(missing.map(|(code, _)| code), Ok(404));
        let Some(icon) = curl_bytes("https://crates.io/favicon.ico") else {
            panic!("favicon bytes did not load");
        };
        assert_ne!(icon, [] as [u8; 0]);
    }
}
