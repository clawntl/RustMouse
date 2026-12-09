//! WAMP v1 messages (the bridge speaks v1 although the binary also carries
//! a `wamp.2.json` string). Each WebSocket text frame is one JSON array whose
//! first element is the type code.

use serde_json::{Value, json};

use crate::{DecodeError, err};

/// Type codes.
pub mod code {
    /// Server → client, first message: `[0, sessionId, 1, serverIdent]`.
    pub const WELCOME: u64 = 0;
    /// `[1, prefix, uri]`: CURIE prefix.
    pub const PREFIX: u64 = 1;
    /// `[2, callId, procUri, args...]`.
    pub const CALL: u64 = 2;
    /// `[3, callId, result]`.
    pub const CALLRESULT: u64 = 3;
    /// `[4, callId, errorUri, errorDesc(, errorDetails)]`.
    pub const CALLERROR: u64 = 4;
    /// `[5, topicUri]`.
    pub const SUBSCRIBE: u64 = 5;
    /// `[6, topicUri]`.
    pub const UNSUBSCRIBE: u64 = 6;
    /// `[7, topicUri, event(, exclude(, eligible))]`.
    pub const PUBLISH: u64 = 7;
    /// `[8, topicUri, event]`.
    pub const EVENT: u64 = 8;
}

/// WAMP protocol version in WELCOME.
pub const PROTOCOL_VERSION: u64 = 1;

/// Server ident the stock bridge sends in WELCOME [trace].
pub const STOCK_SERVER_IDENT: &str =
    "Nl-Proxy v1.5.0.21893 \u{a9} 2000-2025 3Dconnexion. All rights reserved.";

/// One WAMP v1 message.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// Session start.
    Welcome {
        /// Random session id (16 alphanumerics from the stock server).
        session_id: String,
        /// Always [`PROTOCOL_VERSION`].
        protocol_version: u64,
        /// Server identification.
        server_ident: String,
    },
    /// CURIE prefix definition.
    Prefix {
        /// The prefix, e.g. `3dx_rpc`.
        prefix: String,
        /// What it expands to.
        uri: String,
    },
    /// Remote procedure call.
    Call {
        /// Caller-chosen id; the stock clients and server use random strings.
        call_id: String,
        /// Procedure URI or CURIE.
        proc_uri: String,
        /// Arguments.
        args: Vec<Value>,
    },
    /// Successful call result.
    CallResult {
        /// The call's id.
        call_id: String,
        /// The result.
        result: Value,
    },
    /// Failed call.
    CallError {
        /// The call's id.
        call_id: String,
        /// Error URI or CURIE.
        error_uri: String,
        /// Human-readable description.
        desc: String,
        /// Optional details.
        details: Option<Value>,
    },
    /// Subscribe to a topic.
    Subscribe {
        /// Topic URI or CURIE.
        topic: String,
    },
    /// Unsubscribe from a topic.
    Unsubscribe {
        /// Topic URI or CURIE.
        topic: String,
    },
    /// Publish to a topic.
    Publish {
        /// Topic URI or CURIE.
        topic: String,
        /// The event.
        event: Value,
        /// Optional exclude / eligible lists, as sent.
        rest: Vec<Value>,
    },
    /// Event on a subscribed topic.
    Event {
        /// Topic URI or CURIE.
        topic: String,
        /// The event.
        event: Value,
    },
}

fn s(v: Option<&Value>, what: &str) -> Result<String, DecodeError> {
    match v.and_then(Value::as_str) {
        Some(x) => Ok(x.to_owned()),
        None => err(format!("wamp: {what} is not a string")),
    }
}

impl Message {
    /// Decode one text frame.
    pub fn parse(text: &str) -> Result<Self, DecodeError> {
        let v: Value = serde_json::from_str(text).map_err(|e| DecodeError(format!("wamp: {e}")))?;
        Self::from_value(&v)
    }

    /// Decode a parsed JSON array.
    pub fn from_value(v: &Value) -> Result<Self, DecodeError> {
        let Some(a) = v.as_array() else {
            return err("wamp: not an array");
        };
        let Some(ty) = a.first().and_then(Value::as_u64) else {
            return err("wamp: no type code");
        };
        let n = a.len();
        let need = |min: usize| {
            if n < min {
                err(format!("wamp: type {ty} needs {min} elements, has {n}"))
            } else {
                Ok(())
            }
        };
        Ok(match ty {
            code::WELCOME => {
                need(4)?;
                Self::Welcome {
                    session_id: s(a.get(1), "session id")?,
                    protocol_version: a[2].as_u64().unwrap_or(0),
                    server_ident: s(a.get(3), "server ident")?,
                }
            }
            code::PREFIX => {
                need(3)?;
                Self::Prefix {
                    prefix: s(a.get(1), "prefix")?,
                    uri: s(a.get(2), "uri")?,
                }
            }
            code::CALL => {
                need(3)?;
                Self::Call {
                    call_id: s(a.get(1), "call id")?,
                    proc_uri: s(a.get(2), "proc uri")?,
                    args: a[3..].to_vec(),
                }
            }
            code::CALLRESULT => {
                need(3)?;
                Self::CallResult {
                    call_id: s(a.get(1), "call id")?,
                    result: a[2].clone(),
                }
            }
            code::CALLERROR => {
                need(4)?;
                Self::CallError {
                    call_id: s(a.get(1), "call id")?,
                    error_uri: s(a.get(2), "error uri")?,
                    desc: s(a.get(3), "error desc")?,
                    details: a.get(4).cloned(),
                }
            }
            code::SUBSCRIBE => {
                need(2)?;
                Self::Subscribe {
                    topic: s(a.get(1), "topic")?,
                }
            }
            code::UNSUBSCRIBE => {
                need(2)?;
                Self::Unsubscribe {
                    topic: s(a.get(1), "topic")?,
                }
            }
            code::PUBLISH => {
                need(3)?;
                Self::Publish {
                    topic: s(a.get(1), "topic")?,
                    event: a[2].clone(),
                    rest: a[3..].to_vec(),
                }
            }
            code::EVENT => {
                need(3)?;
                Self::Event {
                    topic: s(a.get(1), "topic")?,
                    event: a[2].clone(),
                }
            }
            other => return err(format!("wamp: unknown type {other}")),
        })
    }

    /// Encode as a JSON array.
    pub fn to_value(&self) -> Value {
        match self {
            Self::Welcome {
                session_id,
                protocol_version,
                server_ident,
            } => json!([code::WELCOME, session_id, protocol_version, server_ident]),
            Self::Prefix { prefix, uri } => json!([code::PREFIX, prefix, uri]),
            Self::Call {
                call_id,
                proc_uri,
                args,
            } => {
                let mut a = vec![json!(code::CALL), json!(call_id), json!(proc_uri)];
                a.extend(args.iter().cloned());
                Value::Array(a)
            }
            Self::CallResult { call_id, result } => json!([code::CALLRESULT, call_id, result]),
            Self::CallError {
                call_id,
                error_uri,
                desc,
                details,
            } => {
                let mut a = vec![
                    json!(code::CALLERROR),
                    json!(call_id),
                    json!(error_uri),
                    json!(desc),
                ];
                a.extend(details.iter().cloned());
                Value::Array(a)
            }
            Self::Subscribe { topic } => json!([code::SUBSCRIBE, topic]),
            Self::Unsubscribe { topic } => json!([code::UNSUBSCRIBE, topic]),
            Self::Publish { topic, event, rest } => {
                let mut a = vec![json!(code::PUBLISH), json!(topic), event.clone()];
                a.extend(rest.iter().cloned());
                Value::Array(a)
            }
            Self::Event { topic, event } => json!([code::EVENT, topic, event]),
        }
    }

    /// Encode as the text of one WebSocket frame.
    pub fn to_text(&self) -> String {
        self.to_value().to_string()
    }
}

/// CURIE prefixes declared on one session.
#[derive(Debug, Default, Clone)]
pub struct Prefixes(Vec<(String, String)>);

impl Prefixes {
    /// Record a PREFIX message (a later definition of a prefix wins).
    pub fn define(&mut self, prefix: &str, uri: &str) {
        self.0.retain(|(p, _)| p != prefix);
        self.0.push((prefix.to_owned(), uri.to_owned()));
    }

    /// Expand `prefix:rest` if `prefix` is declared; otherwise return the
    /// input unchanged (it is already a full URI or an unknown CURIE).
    pub fn expand(&self, curie: &str) -> String {
        if let Some((p, rest)) = curie.split_once(':') {
            if let Some((_, uri)) = self.0.iter().find(|(q, _)| q == p) {
                return format!("{uri}{rest}");
            }
        }
        curie.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_round_trips() {
        let text = r#"[0,"ukkbscD5ZR93zLFN",1,"Nl-Proxy v1.5.0.21893 © 2000-2025 3Dconnexion. All rights reserved."]"#;
        let m = Message::parse(text).unwrap();
        match &m {
            Message::Welcome {
                protocol_version,
                server_ident,
                ..
            } => {
                assert_eq!(*protocol_version, PROTOCOL_VERSION);
                assert_eq!(server_ident, STOCK_SERVER_IDENT);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(m.to_text(), text);
    }

    #[test]
    fn prefixes_expand() {
        let mut p = Prefixes::default();
        p.define("3dx_rpc", "wss://127.51.68.120/3dconnexion#");
        assert_eq!(
            p.expand("3dx_rpc:create"),
            "wss://127.51.68.120/3dconnexion#create"
        );
        assert_eq!(p.expand("self:read"), "self:read");
    }
}
