//! Kernel object names, sizes and the request-buffer header layout.
//!
//! Source: siappdll x64 4.3.26171.3006 connect `0x18001c8b0`, send
//! `0x18001ce80`, receive `0x18001cfe0`; s80trans 3.10.26171.3006 map
//! creation `0x180001870`, per-connection map `0x180001e50` (spec §1–§2).

/// Global request/reply mapping.
pub const MEM_MAP: &str = "SpaceWareMemMap";
/// Size of [`MEM_MAP`] as created by the server.
pub const MEM_MAP_SIZE: usize = 0x2191D4;
/// Mutex serialising clients for one exchange.
pub const APP_LOCK: &str = "SpaceWareAppLock";
/// Semaphore released by the client when a request is ready.
pub const DVR_POKE: &str = "SpaceWareDvrPoke";
/// Semaphore released by the server when the reply is ready.
pub const APP_POKE: &str = "SpaceWareAppPoke";
/// Server-internal mutex. Clients never open it.
pub const DVR_LOCK: &str = "SpaceWareDvrLock";
/// Window class siappdll looks for before launching the server.
pub const DRIVER_WINDOW_CLASS: &str = "SpaceWare Driver Class";
/// Security descriptor equivalent to what the server gives its objects:
/// NULL DACL plus a low-integrity mandatory label (observed as a NULL DACL
/// and the label `S:(ML;;NW;;;LW)`; the combined SDDL form is ours).
pub const SDDL: &str = "D:NO_ACCESS_CONTROLS:(ML;;NW;;;LW)";

/// Client timeout waiting for [`APP_LOCK`], in milliseconds.
pub const LOCK_TIMEOUT_MS: u32 = 30_000;
/// Client timeout waiting for [`APP_POKE`], in milliseconds.
pub const REPLY_TIMEOUT_MS: u32 = 20_000;

/// Offset of the u64 server token (`_time64` at creation; 0 = not ready).
pub const HDR_TOKEN: usize = 0x00;
/// Offset of the i32 command (request) or status (reply).
pub const HDR_CMD: usize = 0x08;
/// Offset of the i32 wants-reply flag.
pub const HDR_WANTS_REPLY: usize = 0x0C;
/// Offset of the i32 payload length.
pub const HDR_LEN: usize = 0x10;
/// Offset of the payload.
pub const HDR_DATA: usize = 0x14;
/// Largest payload, as announced by the handshake.
pub const MAX_PAYLOAD: u32 = 2_200_000;
/// Reply status the server writes into [`HDR_CMD`] on success.
pub const STATUS_OK: i32 = 1;

/// Number of per-connection event maps.
pub const MAX_CONNECTIONS: u32 = 100;
/// Size of one per-connection map.
pub const EVENT_MAP_SIZE: usize = 0x710;
/// Size of the ring inside a per-connection map.
pub const RING_SIZE: u32 = 0x708;

/// Name of the per-connection event map `mapNum` (0–99).
pub fn event_map_name(map_num: u32) -> String {
    format!("SpaceWareMemMap{map_num:02}")
}

/// Name of the registered window message for `n`
/// (format string at siappdll x64 `0x1800c3a60`).
pub fn window_message_name(n: u32) -> String {
    format!("SpaceWareMessage{n:02}")
}

/// Fixed-size header of the request buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// Server token.
    pub token: u64,
    /// Command (request) or status (reply).
    pub cmd: i32,
    /// Non-zero when the client waits for a reply.
    pub wants_reply: i32,
    /// Payload length.
    pub len: i32,
}

impl Header {
    /// Reads the header from the start of the mapping.
    pub fn read(buf: &[u8]) -> Result<Self, crate::DecodeError> {
        let mut r = crate::Reader::new(buf);
        Ok(Self {
            token: r.u64()?,
            cmd: r.i32()?,
            wants_reply: r.i32()?,
            len: r.i32()?,
        })
    }

    /// Writes the header to the start of the mapping.
    pub fn write(&self, buf: &mut [u8]) -> Result<(), crate::DecodeError> {
        if buf.len() < HDR_DATA {
            return Err(crate::DecodeError::Truncated);
        }
        buf[HDR_TOKEN..HDR_CMD].copy_from_slice(&self.token.to_le_bytes());
        buf[HDR_CMD..HDR_WANTS_REPLY].copy_from_slice(&self.cmd.to_le_bytes());
        buf[HDR_WANTS_REPLY..HDR_LEN].copy_from_slice(&self.wants_reply.to_le_bytes());
        buf[HDR_LEN..HDR_DATA].copy_from_slice(&self.len.to_le_bytes());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(event_map_name(3), "SpaceWareMemMap03");
        assert_eq!(window_message_name(0), "SpaceWareMessage00");
    }

    #[test]
    fn header_round_trip() {
        let h = Header {
            token: 0x1234_5678,
            cmd: 0x86,
            wants_reply: 1,
            len: 42,
        };
        let mut buf = [0u8; HDR_DATA];
        h.write(&mut buf).unwrap();
        assert_eq!(buf[8], 0x86);
        assert_eq!(Header::read(&buf).unwrap(), h);
    }

    #[test]
    fn ring_fits_map() {
        assert_eq!(8 + RING_SIZE as usize, EVENT_MAP_SIZE);
    }
}
