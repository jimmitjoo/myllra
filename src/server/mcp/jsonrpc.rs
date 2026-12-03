//! JSON-RPC 2.0, as much of it as MCP over HTTP needs: read one message, write one answer.
//! Batches are not supported; MCP dropped them in 2025-06-18.

use serde_json::{Map, Value, json};

/// The body is not JSON.
pub const PARSE_ERROR: i64 = -32700;
/// The JSON is not a JSON-RPC message we take.
pub const INVALID_REQUEST: i64 = -32600;
/// No such method.
pub const METHOD_NOT_FOUND: i64 = -32601;
/// The method exists but its params do not fit.
pub const INVALID_PARAMS: i64 = -32602;

/// One JSON-RPC message from the client.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// Wants an answer. `id` is a string or an integer, echoed as it came.
    Request {
        id: Value,
        method: String,
        /// `None` when missing or null; otherwise an object or an array.
        params: Option<Value>,
    },
    /// Wants no answer.
    Notification { method: String },
    /// The client's answer to a request from the server. This server sends none, so it only
    /// takes these in.
    Response,
}

/// A JSON-RPC error: a code and one sentence.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(INVALID_PARAMS, message)
    }
}

/// A body that could not be read as a request. `id` is the request's id when one could be read,
/// else null.
#[derive(Debug, Clone, PartialEq)]
pub struct EnvelopeError {
    pub id: Value,
    pub error: RpcError,
}

impl EnvelopeError {
    fn new(id: Value, code: i64, message: impl Into<String>) -> Self {
        Self {
            id,
            error: RpcError::new(code, message),
        }
    }

    /// The answer to send.
    pub fn to_answer(&self) -> Value {
        error(self.id.clone(), &self.error)
    }
}

/// Reads one JSON-RPC message from the body.
pub fn parse(body: &[u8]) -> Result<Incoming, EnvelopeError> {
    let value: Value = serde_json::from_slice(body).map_err(|err| {
        EnvelopeError::new(
            Value::Null,
            PARSE_ERROR,
            format!("The body is not JSON ({err}); send one JSON-RPC 2.0 message as JSON."),
        )
    })?;
    let object = match value {
        Value::Object(object) => object,
        Value::Array(_) => {
            return Err(EnvelopeError::new(
                Value::Null,
                INVALID_REQUEST,
                "Batches are not supported; send one JSON-RPC message per request.",
            ));
        }
        _ => {
            return Err(EnvelopeError::new(
                Value::Null,
                INVALID_REQUEST,
                "A JSON-RPC message is a JSON object.",
            ));
        }
    };
    read_object(&object)
}

fn read_object(object: &Map<String, Value>) -> Result<Incoming, EnvelopeError> {
    let id = object.get("id");
    let id_ok = id.is_some_and(is_valid_id);
    // Echo the id in an error only when it is one the client could match.
    let echo = if id_ok {
        id.cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let invalid = |message: &str| EnvelopeError::new(echo.clone(), INVALID_REQUEST, message);

    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(invalid("Set \"jsonrpc\" to \"2.0\"."));
    }
    let method = match object.get("method") {
        Some(Value::String(method)) => method.clone(),
        Some(_) => return Err(invalid("\"method\" must be a string.")),
        None if object.contains_key("result") || object.contains_key("error") => {
            return Ok(Incoming::Response);
        }
        None => return Err(invalid("A request needs a \"method\".")),
    };
    let params = match object.get("params") {
        None | Some(Value::Null) => None,
        Some(params @ (Value::Object(_) | Value::Array(_))) => Some(params.clone()),
        Some(_) => return Err(invalid("\"params\" must be an object.")),
    };
    match id {
        None => Ok(Incoming::Notification { method }),
        Some(id) if id_ok => Ok(Incoming::Request {
            id: id.clone(),
            method,
            params,
        }),
        Some(_) => Err(invalid("\"id\" must be a string or an integer.")),
    }
}

/// MCP allows a string or an integer, and never null.
fn is_valid_id(id: &Value) -> bool {
    match id {
        Value::String(_) => true,
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

/// A success answer.
pub fn result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// An error answer.
pub fn error(id: Value, err: &RpcError) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": err.code, "message": err.message },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(body: &str) -> Result<Incoming, EnvelopeError> {
        parse(body.as_bytes())
    }

    fn code_and_id(body: &str) -> (i64, Value) {
        let err = parse_str(body).unwrap_err();
        (err.error.code, err.id)
    }

    #[test]
    fn reads_a_request() {
        let got = parse_str(r#"{"jsonrpc":"2.0","id":7,"method":"tools/list"}"#).unwrap();
        assert_eq!(
            got,
            Incoming::Request {
                id: json!(7),
                method: "tools/list".into(),
                params: None,
            }
        );
        let got = parse_str(r#"{"jsonrpc":"2.0","id":"a","method":"x","params":{"k":1}}"#).unwrap();
        assert_eq!(
            got,
            Incoming::Request {
                id: json!("a"),
                method: "x".into(),
                params: Some(json!({ "k": 1 })),
            }
        );
    }

    #[test]
    fn null_params_count_as_none_and_an_array_is_kept_for_the_method_to_refuse() {
        let got = parse_str(r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":null}"#).unwrap();
        assert!(matches!(got, Incoming::Request { params: None, .. }));
        let got = parse_str(r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":[1]}"#).unwrap();
        assert!(matches!(
            got,
            Incoming::Request {
                params: Some(Value::Array(_)),
                ..
            }
        ));
    }

    #[test]
    fn reads_a_notification_and_a_response() {
        assert_eq!(
            parse_str(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).unwrap(),
            Incoming::Notification {
                method: "notifications/initialized".into()
            }
        );
        assert_eq!(
            parse_str(r#"{"jsonrpc":"2.0","id":3,"result":{}}"#).unwrap(),
            Incoming::Response
        );
        assert_eq!(
            parse_str(r#"{"jsonrpc":"2.0","id":3,"error":{"code":1,"message":"no"}}"#).unwrap(),
            Incoming::Response
        );
    }

    #[test]
    fn a_body_that_is_not_json_is_a_parse_error_with_a_null_id() {
        for body in ["", "{", "not json", "{\"jsonrpc\":\"2.0\",}"] {
            assert_eq!(code_and_id(body), (PARSE_ERROR, Value::Null), "{body:?}");
        }
        let err = parse(&[0xff, 0xfe]).unwrap_err();
        assert_eq!(err.error.code, PARSE_ERROR);
    }

    #[test]
    fn a_batch_is_refused() {
        let err = parse_str(r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#).unwrap_err();
        assert_eq!(err.error.code, INVALID_REQUEST);
        assert_eq!(err.id, Value::Null);
        assert!(err.error.message.contains("Batches are not supported"));
        assert_eq!(code_and_id("[]"), (INVALID_REQUEST, Value::Null));
    }

    #[test]
    fn json_that_is_not_a_request_is_invalid() {
        for body in [
            "5",
            "\"ping\"",
            "null",
            r#"{"id":1,"method":"ping"}"#,
            r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":1}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":5}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":"x"}"#,
            r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":1.5,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":{},"method":"ping"}"#,
        ] {
            let (code, _) = code_and_id(body);
            assert_eq!(code, INVALID_REQUEST, "{body}");
        }
    }

    #[test]
    fn an_invalid_request_echoes_a_good_id_only() {
        assert_eq!(
            code_and_id(r#"{"jsonrpc":"1.0","id":9,"method":"ping"}"#),
            (INVALID_REQUEST, json!(9))
        );
        assert_eq!(
            code_and_id(r#"{"jsonrpc":"2.0","id":[9],"method":"ping"}"#),
            (INVALID_REQUEST, Value::Null)
        );
    }

    #[test]
    fn answers_have_the_json_rpc_shape() {
        assert_eq!(
            result(json!(1), json!({})),
            json!({ "jsonrpc": "2.0", "id": 1, "result": {} })
        );
        assert_eq!(
            error(json!("x"), &RpcError::new(METHOD_NOT_FOUND, "No.")),
            json!({
                "jsonrpc": "2.0",
                "id": "x",
                "error": { "code": -32601, "message": "No." },
            })
        );
        let err = parse_str("[]").unwrap_err();
        assert_eq!(err.to_answer()["id"], Value::Null);
        assert_eq!(err.to_answer()["error"]["code"], json!(-32600));
    }
}
