//! RFC 8058 one-click List-Unsubscribe and RFC 2369 `mailto:` / HTTPS fallback.
//!
//! Privacy invariant (`ACCOUNTS.md` §5): unsubscribe HTTP POSTs go directly from this device
//! to the sender's HTTPS endpoint; nothing ever passes through Pentelic servers.

use std::time::Duration;

/// A parsed `mailto:` unsubscribe target from a `List-Unsubscribe` header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailtoTarget {
    pub to: String,
    pub subject: String,
    pub body: String,
}

/// Unsubscribe mechanisms parsed from a message's RFC 5322 headers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnsubscribeInfo {
    /// RFC 8058 HTTPS URL paired with `List-Unsubscribe-Post: List-Unsubscribe=One-Click`.
    pub one_click_url: Option<String>,
    /// HTTPS URL without `List-Unsubscribe-Post` (requires opening in browser).
    pub http_url: Option<String>,
    /// RFC 2369 `mailto:` target.
    pub mailto: Option<MailtoTarget>,
}

impl UnsubscribeInfo {
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.one_click_url.is_none() && self.http_url.is_none() && self.mailto.is_none()
    }
}

/// Extracts `List-Unsubscribe` and `List-Unsubscribe-Post` from raw RFC 5322 message bytes.
pub fn parse_headers(raw: &[u8]) -> UnsubscribeInfo {
    let header_bytes = split_headers(raw);
    let text = String::from_utf8_lossy(header_bytes);
    let mut list_unsub: Vec<String> = Vec::new();
    let mut list_unsub_post: Vec<String> = Vec::new();

    let mut cur_name: Option<String> = None;
    let mut cur_val = String::new();
    let mut flush = |name: Option<String>, val: &mut String| {
        let Some(n) = name else { return };
        let v = std::mem::take(val).trim().to_owned();
        if n.eq_ignore_ascii_case("list-unsubscribe") {
            list_unsub.push(v);
        } else if n.eq_ignore_ascii_case("list-unsubscribe-post") {
            list_unsub_post.push(v);
        }
    };

    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            break;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if cur_name.is_some() {
                cur_val.push(' ');
                cur_val.push_str(line.trim());
            }
        } else if let Some((name, val)) = line.split_once(':') {
            flush(cur_name.take(), &mut cur_val);
            cur_name = Some(name.trim().to_owned());
            cur_val = val.trim().to_owned();
        }
    }
    flush(cur_name.take(), &mut cur_val);

    let has_one_click = list_unsub_post.iter().any(|v| v.to_ascii_lowercase().split(';').any(|p| p.trim() == "list-unsubscribe=one-click"));

    let mut https_url = None;
    let mut mailto = None;
    for raw_hdr in &list_unsub {
        for uri in extract_angle_uris(raw_hdr) {
            let trimmed = uri.trim();
            if https_url.is_none() && trimmed.to_ascii_lowercase().starts_with("https://") {
                https_url = Some(trimmed.to_owned());
            } else if mailto.is_none() && trimmed.to_ascii_lowercase().starts_with("mailto:") {
                mailto = parse_mailto(trimmed);
            }
        }
    }

    if has_one_click && let Some(url) = https_url {
        UnsubscribeInfo { one_click_url: Some(url), http_url: None, mailto }
    } else {
        UnsubscribeInfo { one_click_url: None, http_url: https_url, mailto }
    }
}

fn split_headers(raw: &[u8]) -> &[u8] {
    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
        &raw[..pos]
    } else if let Some(pos) = raw.windows(2).position(|w| w == b"\n\n") {
        &raw[..pos]
    } else {
        raw
    }
}

fn extract_angle_uris(header: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = header;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('>') else { break };
        out.push(&after[..close]);
        rest = &after[close + 1..];
    }
    out
}

fn parse_mailto(uri: &str) -> Option<MailtoTarget> {
    let rest = uri.get(7..)?;
    let (addr, query) = rest.split_once('?').unwrap_or((rest, ""));
    let to = percent_decode(addr.trim());
    if !to.contains('@') {
        return None;
    }
    let mut subject = "Unsubscribe".to_owned();
    let mut body = String::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k.eq_ignore_ascii_case("subject") {
            subject = percent_decode(v);
        } else if k.eq_ignore_ascii_case("body") {
            body = percent_decode(v);
        }
    }
    Some(MailtoTarget { to, subject, body })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex_str, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Executes an RFC 8058 one-click unsubscribe `POST` directly from this device.
///
/// Only HTTPS URLs are accepted in production builds; no cookies or Pentelic credentials are sent.
pub async fn post_one_click(url: &str) -> Result<(), String> {
    let allowed =
        url.starts_with("https://") || (cfg!(test) && (url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:")));
    if !allowed {
        return Err("Refused non-HTTPS List-Unsubscribe URL".into());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;
    let resp = client
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body("List-Unsubscribe=One-Click")
        .send()
        .await
        .map_err(|e| format!("Unsubscribe request failed: {e}"))?;
    if resp.status().is_success() { Ok(()) } else { Err(format!("Server returned HTTP {}", resp.status().as_u16())) }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc_8058_one_click_and_mailto_headers() {
        let raw = concat!(
            "From: News <news@lakeside.example>\r\n",
            "List-Unsubscribe: <mailto:unsub@lakeside.example?subject=Leave%20List&body=stop>,\r\n",
            "  <https://lists.lakeside.example/unsub/abc123>\r\n",
            "List-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n",
            "Subject: Weekly digest\r\n\r\nHello!",
        )
        .as_bytes();
        let info = parse_headers(raw);
        assert_eq!(info.one_click_url.as_deref(), Some("https://lists.lakeside.example/unsub/abc123"));
        assert_eq!(info.http_url, None);
        assert_eq!(
            info.mailto,
            Some(MailtoTarget { to: "unsub@lakeside.example".into(), subject: "Leave List".into(), body: "stop".into() })
        );
    }

    #[test]
    fn rejects_plain_http_list_unsubscribe_urls() {
        let raw = b"List-Unsubscribe: <http://insecure.example/unsub>\r\n\
List-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n\r\nHi";
        let info = parse_headers(raw);
        assert!(info.is_empty());
    }

    #[test]
    fn url_without_one_click_post_is_browser_fallback() {
        let raw = b"List-Unsubscribe: <https://lists.lakeside.example/manage>\r\n\r\nHi";
        let info = parse_headers(raw);
        assert_eq!(info.one_click_url, None);
        assert_eq!(info.http_url.as_deref(), Some("https://lists.lakeside.example/manage"));
    }

    #[tokio::test]
    async fn one_click_post_sends_rfc_8058_body() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await.unwrap();
            req
        });
        let url = format!("http://{addr}/unsub");
        post_one_click(&url).await.unwrap();
        let req = server.await.unwrap();
        assert!(req.starts_with("POST /unsub "));
        assert!(req.to_ascii_lowercase().contains("content-type: application/x-www-form-urlencoded"));
        assert!(req.ends_with("List-Unsubscribe=One-Click"));
    }

    #[tokio::test]
    async fn rejects_non_https_in_post_one_click() {
        let err = post_one_click("http://evil.example/unsub").await.unwrap_err();
        assert!(err.contains("HTTPS"));
    }
}
