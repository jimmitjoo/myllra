//! The MCP protocol versions this server speaks, and the `MCP-Protocol-Version` header.

use axum::http::HeaderMap;

use super::super::error::{ApiError, ApiResult};

/// Newest first. The tools, `instructions` and plain JSON answers mean the same in each.
pub const SUPPORTED: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// The header a client sends on each request after `initialize`.
pub const HEADER: &str = "mcp-protocol-version";

/// The version to answer `initialize` with: the client's when this server speaks it, else the
/// newest, and the client decides whether it can go on.
pub fn negotiate(client: &str) -> &'static str {
    SUPPORTED
        .iter()
        .find(|v| **v == client)
        .copied()
        .unwrap_or(SUPPORTED[0])
}

/// No header is fine: clients older than 2025-06-18 send none. A version this server does not
/// speak is 400 `invalid`.
pub fn check_header(headers: &HeaderMap) -> ApiResult<()> {
    let Some(value) = headers.get(HEADER) else {
        return Ok(());
    };
    match value.to_str() {
        Ok(v) if SUPPORTED.contains(&v) => Ok(()),
        _ => Err(ApiError::invalid(format!(
            "This server does not speak the MCP-Protocol-Version you sent; it speaks {}. \
             Initialize again.",
            SUPPORTED.join(", ")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use axum::http::StatusCode;

    #[test]
    fn negotiate_keeps_a_known_version_and_else_offers_the_newest() {
        for v in SUPPORTED {
            assert_eq!(negotiate(v), v);
        }
        assert_eq!(negotiate("2099-01-01"), "2025-11-25");
        assert_eq!(negotiate(""), "2025-11-25");
        assert_eq!(negotiate("2025-06-18 "), "2025-11-25");
    }

    fn with(value: &[u8]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(HEADER, HeaderValue::from_bytes(value).unwrap());
        headers
    }

    #[test]
    fn the_header_may_be_missing_or_a_known_version() {
        assert!(check_header(&HeaderMap::new()).is_ok());
        for v in SUPPORTED {
            assert!(check_header(&with(v.as_bytes())).is_ok(), "{v}");
        }
    }

    #[test]
    fn any_other_value_is_400_invalid() {
        for value in [&b"2099-01-01"[..], b"", b"latest", "2025-06-18é".as_bytes()] {
            let err = check_header(&with(value)).unwrap_err();
            assert_eq!(err.status, StatusCode::BAD_REQUEST);
            assert_eq!(err.code, "invalid");
            assert!(err.message.contains("2025-11-25"));
        }
    }
}
