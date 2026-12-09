//! The 3Dconnexion RPC layer the bridge runs over WAMP v1 [trace: Onshape].
//!
//! Page → server: ordinary CALLs of `3dx_rpc:create` and `3dx_rpc:update`.
//! Server → page: WAMP v1 has no server-to-client RPC, so the server wraps a
//! CALL inside an EVENT on the controller topic
//! (`3dconnexion:3dcontroller/<instance>`), and the page answers with a plain
//! CALLRESULT or CALLERROR carrying that inner call's id.

use serde_json::{Map, Value, json};

use crate::wamp::{Message, code};
use crate::{DecodeError, err};

/// The PREFIX declarations Onshape sends right after WELCOME. `self` names the
/// page itself (the document URL) and is per session.
pub const PREFIX_3DX_RPC: (&str, &str) = ("3dx_rpc", "wss://127.51.68.120/3dconnexion#");
/// See [`PREFIX_3DX_RPC`].
pub const PREFIX_3DCONNEXION: (&str, &str) = ("3dconnexion", "wss://127.51.68.120/3dconnexion");

/// `3dx_rpc:create`.
pub const PROC_CREATE: &str = "3dx_rpc:create";
/// `3dx_rpc:update`.
pub const PROC_UPDATE: &str = "3dx_rpc:update";
/// Object type of the first create: the device connection.
pub const TYPE_3DMOUSE: &str = "3dconnexion:3dmouse";
/// Object type of the second create: one navigation controller (one view).
pub const TYPE_3DCONTROLLER: &str = "3dconnexion:3dcontroller";
/// Inner procedure: read a property from the page.
pub const SELF_READ: &str = "self:read";
/// Inner procedure: write a property to the page.
pub const SELF_UPDATE: &str = "self:update";

/// Topic of a controller instance.
pub fn controller_topic(instance: u64) -> String {
    format!("{TYPE_3DCONTROLLER}/{instance}")
}

/// Instance number from a controller topic or target.
pub fn controller_instance(uri: &str) -> Option<u64> {
    uri.strip_prefix(TYPE_3DCONTROLLER)?
        .strip_prefix('/')?
        .parse()
        .ok()
}

/// A page → server call, decoded.
#[derive(Debug, Clone, PartialEq)]
pub enum ClientCall {
    /// `create("3dconnexion:3dmouse", version)`; result `{"connexion": id}`.
    CreateMouse {
        /// Client library version, e.g. "0.6.0".
        version: String,
    },
    /// `create("3dconnexion:3dcontroller", connexion, options)`; result
    /// `{"instance": n}`.
    CreateController {
        /// The id from [`ClientCall::CreateMouse`]'s result.
        connexion: String,
        /// `{"version":0.6,"name":"Onshape","rowMajorOrder":false}`.
        options: Map<String, Value>,
    },
    /// `update(target, properties)`; result `{}`. Onshape sends `focus`,
    /// `frame` (`{"timingSource":1}` once, then `{"time": ms}` every
    /// animation frame while moving), `commands` and `images`.
    Update {
        /// Controller topic.
        target: String,
        /// Properties to set.
        properties: Map<String, Value>,
    },
}

impl ClientCall {
    /// Decode the procedure and arguments of a CALL.
    pub fn from_call(proc_uri: &str, args: &[Value]) -> Result<Self, DecodeError> {
        let str_at = |i: usize| args.get(i).and_then(Value::as_str);
        match (proc_uri, str_at(0)) {
            (PROC_CREATE, Some(TYPE_3DMOUSE)) => match str_at(1) {
                Some(v) => Ok(Self::CreateMouse {
                    version: v.to_owned(),
                }),
                None => err("create 3dmouse: version"),
            },
            (PROC_CREATE, Some(TYPE_3DCONTROLLER)) => {
                match (str_at(1), args.get(2).and_then(Value::as_object)) {
                    (Some(c), Some(o)) => Ok(Self::CreateController {
                        connexion: c.to_owned(),
                        options: o.clone(),
                    }),
                    _ => err("create 3dcontroller: arguments"),
                }
            }
            (PROC_UPDATE, Some(target)) => match args.get(1).and_then(Value::as_object) {
                Some(p) => Ok(Self::Update {
                    target: target.to_owned(),
                    properties: p.clone(),
                }),
                None => err("update: properties"),
            },
            _ => err(format!("unknown call {proc_uri}")),
        }
    }

    /// Procedure URI and arguments.
    pub fn to_call(&self) -> (&'static str, Vec<Value>) {
        match self {
            Self::CreateMouse { version } => {
                (PROC_CREATE, vec![json!(TYPE_3DMOUSE), json!(version)])
            }
            Self::CreateController { connexion, options } => (
                PROC_CREATE,
                vec![
                    json!(TYPE_3DCONTROLLER),
                    json!(connexion),
                    Value::Object(options.clone()),
                ],
            ),
            Self::Update { target, properties } => (
                PROC_UPDATE,
                vec![json!(target), Value::Object(properties.clone())],
            ),
        }
    }
}

/// A server → page call carried in an EVENT:
/// `[2, callId, "self:read", "", property]` or
/// `[2, callId, "self:update", "", property, value]`.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerCall {
    /// Id the page echoes in its CALLRESULT / CALLERROR.
    pub call_id: String,
    /// Read or update.
    pub op: PropertyOp,
    /// NavLib property name, e.g. `view.affine`.
    pub property: String,
}

/// What a [`ServerCall`] does.
#[derive(Debug, Clone, PartialEq)]
pub enum PropertyOp {
    /// Read; the page answers with the value (or `null`, or a CALLERROR).
    Read,
    /// Write `value`; the page answers `null` (or a CALLERROR).
    Update(Value),
}

impl ServerCall {
    /// Decode the event payload of an EVENT.
    pub fn from_event(event: &Value) -> Result<Self, DecodeError> {
        let Some(a) = event.as_array() else {
            return err("server call: not an array");
        };
        let field = |i: usize| a.get(i).and_then(Value::as_str);
        if a.first().and_then(Value::as_u64) != Some(code::CALL) {
            return err("server call: not a CALL");
        }
        if field(3) != Some("") {
            return err("server call: element 3 is not \"\"");
        }
        let (Some(id), Some(proc_uri), Some(property)) = (field(1), field(2), field(4)) else {
            return err("server call: fields");
        };
        let op = match (proc_uri, a.len()) {
            (SELF_READ, 5) => PropertyOp::Read,
            (SELF_UPDATE, 6) => PropertyOp::Update(a[5].clone()),
            _ => return err(format!("server call: {proc_uri} with {} elements", a.len())),
        };
        Ok(Self {
            call_id: id.to_owned(),
            op,
            property: property.to_owned(),
        })
    }

    /// The EVENT payload.
    pub fn to_event(&self) -> Value {
        match &self.op {
            PropertyOp::Read => json!([code::CALL, self.call_id, SELF_READ, "", self.property]),
            PropertyOp::Update(v) => {
                json!([code::CALL, self.call_id, SELF_UPDATE, "", self.property, v])
            }
        }
    }

    /// The whole EVENT message on a controller's topic.
    pub fn to_message(&self, instance: u64) -> Message {
        Message::Event {
            topic: controller_topic(instance),
            event: self.to_event(),
        }
    }

    /// Error URI a page uses when it rejects this call, e.g.
    /// `self:read#generic` with description "view.rotatable unknown property".
    pub fn generic_error_uri(&self) -> String {
        let p = match self.op {
            PropertyOp::Read => SELF_READ,
            PropertyOp::Update(_) => SELF_UPDATE,
        };
        format!("{p}#generic")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_call_round_trips() {
        let e = json!([2, "8jVioMDfIr0duhPm", "self:update", "", "motion", true]);
        let c = ServerCall::from_event(&e).unwrap();
        assert_eq!(c.property, "motion");
        assert_eq!(c.op, PropertyOp::Update(json!(true)));
        assert_eq!(c.to_event(), e);
        assert_eq!(c.generic_error_uri(), "self:update#generic");
        assert_eq!(
            controller_instance(&controller_topic(990787262)),
            Some(990787262)
        );
    }
}
