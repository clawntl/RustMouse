//! Finding the bridge: fixed address, HTTPS discovery endpoint.

use serde_json::{Value, json};

use crate::{DecodeError, err};

/// Loopback address the stock bridge listens on (FINDINGS §2).
pub const HOST: &str = "127.51.68.120";
/// HTTPS port of the discovery endpoint.
pub const HTTPS_PORT: u16 = 8181;
/// WSS port the stock bridge reports [trace].
pub const WSS_PORT: u16 = 8182;
/// Discovery path. The browser sends `GET` with `Origin` set to the web
/// app; the reply carries `Access-Control-Allow-Origin` echoing it [trace].
pub const NLPROXY_PATH: &str = "/3dconnexion/nlproxy";
/// WebSocket subprotocol the browser asks for and the server accepts. The
/// browser also offers `permessage-deflate`; the stock server declines it.
pub const SUBPROTOCOL: &str = "wamp";
/// `Server` header of every stock response.
pub const SERVER_HEADER: &str = "3DxNLServer";

/// Body of the discovery reply. Stock sends exactly
/// `{ "port" : 8182, "version" : "1.5.0.21893" }` (44 bytes) [trace].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NlProxyInfo {
    /// WSS port to connect to.
    pub port: u16,
    /// Bridge version string.
    pub version: String,
}

impl NlProxyInfo {
    /// Parse the reply body.
    pub fn parse(body: &str) -> Result<Self, DecodeError> {
        let v: Value =
            serde_json::from_str(body).map_err(|e| DecodeError(format!("nlproxy body: {e}")))?;
        let Some(port) = v["port"].as_u64().and_then(|p| u16::try_from(p).ok()) else {
            return err("nlproxy body: port");
        };
        let Some(version) = v["version"].as_str() else {
            return err("nlproxy body: version");
        };
        Ok(Self {
            port,
            version: version.to_owned(),
        })
    }

    /// The body exactly as the stock server writes it.
    pub fn to_stock_body(&self) -> String {
        format!(
            "{{ \"port\" : {}, \"version\" : {} }}",
            self.port,
            json!(self.version)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_body_round_trips() {
        let body = r#"{ "port" : 8182, "version" : "1.5.0.21893" }"#;
        assert_eq!(body.len(), 44, "Content-Length of the stock reply");
        let info = NlProxyInfo::parse(body).unwrap();
        assert_eq!(info.port, WSS_PORT);
        assert_eq!(info.to_stock_body(), body);
    }
}
