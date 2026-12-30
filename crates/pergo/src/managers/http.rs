//! HTTP fetches through the bundled `curl.exe`.
//!
//! Registry lookups, catalog search, release metadata, and the icon
//! fallback all shell out to curl hidden, so no HTTP dependency (and its
//! TLS stack) is needed. Responses are decompressed in transit
//! (`--compressed`) because some registry documents are megabytes of JSON.

use super::command;

/// User-Agent for registry HTTP lookups. crates.io rejects requests
/// without a descriptive agent; other registries accept it too.
pub fn user_agent() -> String {
    format!(
        "pergo/{} (+https://github.com/Double77x/pergo)",
        env!("CARGO_PKG_VERSION")
    )
}

/// Fetch a URL's body, or `None` when curl fails to run or exits nonzero.
pub fn curl_text(url: &str) -> Option<String> {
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

/// Fetch a URL and parse the body as JSON.
pub fn curl_json(url: &str) -> Option<serde_json::Value> {
    serde_json::from_str(&curl_text(url)?).ok()
}

/// Fetch a URL with its HTTP status code. Used by search endpoints that
/// report failures in the status line instead of the body.
pub fn curl_fetch(url: &str) -> Result<(u16, String), String> {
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

/// Fetch a URL's raw bytes (package website icons). Short timeouts and a
/// size cap keep a slow or huge response off the icon worker threads.
pub fn curl_bytes(url: &str) -> Option<Vec<u8>> {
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
