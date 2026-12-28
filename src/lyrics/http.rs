//! Minimal HTTPS GET helper built on the system's `/usr/bin/curl`.
//!
//! The app has no third-party dependencies and does not link a TLS stack; curl
//! is part of macOS and gives us HTTPS, redirects, and timeouts in one place.

use std::process::Command;

pub(crate) struct HttpResponse {
    pub(crate) status: u16,
    pub(crate) body: Vec<u8>,
    /// Seconds from a `Retry-After` response header, when present and numeric.
    pub(crate) retry_after: Option<u64>,
}

/// Splits curl's `--write-out "\n%{http_code}\n%header{retry-after}"` suffix
/// from the response body.
fn split_write_out(output: &[u8]) -> Option<(u16, Option<u64>, &[u8])> {
    let retry_line_end = output.iter().rposition(|&byte| byte == b'\n')?;
    let retry_text = std::str::from_utf8(&output[retry_line_end + 1..]).ok()?;
    let before_retry = &output[..retry_line_end];
    let status_line_end = before_retry.iter().rposition(|&byte| byte == b'\n')?;
    let status_text = std::str::from_utf8(&before_retry[status_line_end + 1..]).ok()?;
    let status = status_text.trim().parse::<u16>().ok()?;
    let retry_after = retry_text.trim().parse::<u64>().ok();
    Some((status, retry_after, &before_retry[..status_line_end]))
}

pub(crate) fn get(
    url: &str,
    user_agent: &str,
    accept: &str,
    max_bytes: usize,
    timeout_secs: u64,
) -> Result<HttpResponse, String> {
    let output = Command::new("/usr/bin/curl")
        .arg("--silent")
        .arg("--show-error")
        .arg("--location")
        .arg("--connect-timeout")
        .arg("5")
        .arg("--max-time")
        .arg(timeout_secs.to_string())
        .arg("--max-filesize")
        .arg(max_bytes.to_string())
        .arg("--user-agent")
        .arg(user_agent)
        .arg("--header")
        .arg(format!("Accept: {accept}"))
        .arg("--write-out")
        .arg("\n%{http_code}\n%header{retry-after}")
        .arg(url)
        .output()
        .map_err(|error| format!("could not run curl: {error}"))?;

    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if message.is_empty() {
            format!("curl failed with {}", output.status)
        } else {
            message
        });
    }

    let Some((status, retry_after, body)) = split_write_out(&output.stdout) else {
        return Err("curl response is missing its status code".into());
    };
    if body.len() > max_bytes {
        return Err("response is larger than the allowed limit".into());
    }

    Ok(HttpResponse {
        status,
        body: body.to_vec(),
        retry_after,
    })
}

/// Percent-encodes a query-string component (RFC 3986 unreserved bytes).
pub(crate) fn encode_component(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(char::from(byte));
            }
            _ => {
                use std::fmt::Write;
                let _ = write!(encoded, "%{byte:02X}");
            }
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::{encode_component, split_write_out};

    #[test]
    fn encodes_query_components() {
        assert_eq!(encode_component("In My Room"), "In%20My%20Room");
        assert_eq!(
            encode_component("Hell's Pit & Rain"),
            "Hell%27s%20Pit%20%26%20Rain"
        );
        assert_eq!(encode_component("café"), "caf%C3%A9");
        assert_eq!(encode_component("a-b_c.d~e"), "a-b_c.d~e");
    }

    #[test]
    fn splits_status_and_retry_header_from_the_body() {
        let (status, retry, body) = split_write_out(b"{\"x\":1}\n429\n17").unwrap();
        assert_eq!(status, 429);
        assert_eq!(retry, Some(17));
        assert_eq!(body, b"{\"x\":1}");

        let (status, retry, body) = split_write_out(b"body\nwith\nlines\n200\n").unwrap();
        assert_eq!(status, 200);
        assert_eq!(retry, None);
        assert_eq!(body, b"body\nwith\nlines");

        let (status, retry, body) =
            split_write_out(b"\n200\nWed, 21 Oct 2015 07:28:00 GMT").unwrap();
        assert_eq!(status, 200);
        assert_eq!(retry, None);
        assert_eq!(body, b"");

        assert!(split_write_out(b"no suffix").is_none());
    }
}
