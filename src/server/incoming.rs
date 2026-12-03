//! What a hook's body turns into. SPEC.md, "Hooks", gives the rule. No database here.

use serde_json::Value;

use super::error::{ApiError, ApiResult};
use super::{rules, secrets};

/// The message a hook post makes, before it is stored.
#[derive(PartialEq, Eq)]
pub struct Incoming {
    /// Masked and cut to fit.
    pub text: String,
    /// Makes a repeat of the same alarm harmless while the first is open.
    pub key: Option<String>,
}

/// Leaves the text out on purpose: it is a message's text and must not reach a log.
impl std::fmt::Debug for Incoming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Incoming({} bytes)", self.text.len())
    }
}

/// Reads a hook's body. `query_key` is the `key` query parameter; a `key` in a JSON object wins.
///
/// - A JSON object with a string in `text`, else `content`, else `message`: that string.
/// - Any other JSON: the document, pretty-printed.
/// - Any other body: the body, which must be UTF-8.
///
/// Each NUL becomes U+FFFD, since Postgres keeps none and the alarm must not be lost. Then
/// secrets are masked, then a text over 16 KiB is cut.
pub fn parse(body: &[u8], query_key: Option<String>) -> ApiResult<Incoming> {
    let (text, json_key) = match serde_json::from_slice::<Value>(body) {
        Ok(doc) => from_json(doc)?,
        Err(_) => match std::str::from_utf8(body) {
            Ok(text) => (text.to_owned(), None),
            Err(_) => {
                return Err(ApiError::invalid(
                    "The body is neither JSON nor UTF-8 text; send one of those.",
                ));
            }
        },
    };
    if text.is_empty() {
        return Err(ApiError::invalid(
            "The hook post has no text; send a body, or JSON with \"text\".",
        ));
    }
    let key = rules::hook_key(json_key.or(query_key))?;
    let text = rules::cut(secrets::mask(&rules::replace_nul(text)));
    Ok(Incoming { text, key })
}

fn from_json(doc: Value) -> ApiResult<(String, Option<String>)> {
    if let Value::Object(map) = &doc {
        let key = map.get("key").and_then(Value::as_str).map(str::to_owned);
        let field = ["text", "content", "message"]
            .iter()
            .find_map(|name| map.get(*name).and_then(Value::as_str));
        if let Some(text) = field {
            return Ok((text.to_owned(), key));
        }
        return Ok((pretty(&doc)?, key));
    }
    Ok((pretty(&doc)?, None))
}

fn pretty(doc: &Value) -> ApiResult<String> {
    serde_json::to_string_pretty(doc).map_err(|_| ApiError::internal())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::MAX_TEXT_BYTES;

    fn text_of(body: &str) -> String {
        parse(body.as_bytes(), None).unwrap().text
    }

    #[test]
    fn text_field() {
        assert_eq!(text_of(r#"{"text": "disk full"}"#), "disk full");
    }

    #[test]
    fn content_field_as_discord_sends() {
        assert_eq!(
            text_of(r#"{"content": "deploy done", "username": "ci"}"#),
            "deploy done"
        );
    }

    #[test]
    fn message_field() {
        assert_eq!(text_of(r#"{"message": "hi"}"#), "hi");
    }

    #[test]
    fn text_wins_over_content_and_message() {
        assert_eq!(
            text_of(r#"{"message": "m", "content": "c", "text": "t"}"#),
            "t"
        );
        assert_eq!(text_of(r#"{"message": "m", "content": "c"}"#), "c");
    }

    #[test]
    fn a_field_that_is_not_a_string_is_skipped() {
        assert_eq!(text_of(r#"{"text": 5, "content": "c"}"#), "c");
    }

    #[test]
    fn other_json_is_pretty_printed() {
        let out = text_of(r#"{"alert":"cpu","value":97}"#);
        assert_eq!(out, "{\n  \"alert\": \"cpu\",\n  \"value\": 97\n}");
        assert_eq!(text_of("[1,2]"), "[\n  1,\n  2\n]");
        assert_eq!(text_of("42"), "42");
    }

    #[test]
    fn plain_text_body() {
        assert_eq!(
            text_of("Disk on db-1 is 91 % full."),
            "Disk on db-1 is 91 % full."
        );
        assert_eq!(text_of("  spaced  "), "  spaced  ");
    }

    #[test]
    fn body_that_is_not_utf8_is_refused() {
        let err = parse(&[0xff, 0xfe, 0x00], None).unwrap_err();
        assert_eq!(err.code, "invalid");
    }

    #[test]
    fn empty_text_is_refused() {
        assert!(parse(b"", None).is_err());
        assert!(parse(br#"{"text": ""}"#, None).is_err());
    }

    #[test]
    fn key_from_json_wins_over_query() {
        let got = parse(br#"{"text": "x", "key": "a"}"#, Some("b".into())).unwrap();
        assert_eq!(got.key.as_deref(), Some("a"));
        let got = parse(br#"{"text": "x"}"#, Some("b".into())).unwrap();
        assert_eq!(got.key.as_deref(), Some("b"));
        let got = parse(b"plain", Some("q".into())).unwrap();
        assert_eq!(got.key.as_deref(), Some("q"));
        let got = parse(b"plain", None).unwrap();
        assert_eq!(got.key, None);
    }

    #[test]
    fn key_bounds() {
        assert!(parse(b"x", Some(String::new())).is_err());
        assert!(parse(b"x", Some("k".repeat(201))).is_err());
        let long = format!(r#"{{"text":"x","key":"{}"}}"#, "k".repeat(201));
        assert!(parse(long.as_bytes(), None).is_err());
    }

    #[test]
    fn secrets_are_masked() {
        let body = r#"{"text": "token ghp_AbCdEfGhIjKlMnOp0123 leaked"}"#;
        assert_eq!(text_of(body), "token [secret removed] leaked");
    }

    #[test]
    fn long_text_is_cut_on_a_character_boundary() {
        let body = "ö".repeat(10_000);
        let out = text_of(&body);
        assert!(out.len() <= MAX_TEXT_BYTES);
        assert!(out.ends_with("… [cut]"));
        assert!(out.trim_end_matches("… [cut]").chars().all(|c| c == 'ö'));
    }

    #[test]
    fn nul_becomes_the_replacement_character() {
        assert_eq!(text_of("a\0b"), "a\u{FFFD}b");
        assert_eq!(text_of(r#"{"text": "a\u0000b"}"#), "a\u{FFFD}b");
        // A NUL in the key is refused: the key is not text to keep, it is a name to match.
        assert!(parse(br#"{"text": "x", "key": "a\u0000"}"#, None).is_err());
    }

    #[test]
    fn debug_hides_the_text() {
        let got = parse(b"very private words", None).unwrap();
        assert!(!format!("{got:?}").contains("private"));
    }
}
