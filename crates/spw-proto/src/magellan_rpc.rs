//! The "Magellan3DController" RPC interface.
//!
//! CATIA (and so 3DEXPERIENCE) finds the driver through local RPC before it
//! uses the window messages in [`crate::magellan`]. Description:
//! `docs/spec/magellan.md` §8.
//!
//! Provenance: `Mgl3DCtlrRPCService.exe` 2.0.26171.3006 (SHA-256
//! `2db2dc79…738d`, endpoints `0x140006600` and `0x140006680`) and `mwmtrans.dll`
//! 2.8.26171.3006 (SHA-256 `c3e6c7e3…4018`, server thread `0x1800024d0`),
//! both 3DxWare 10.9.14; caller: `CATVisFoundation.dll` (SHA-256
//! `32d7cc63…1d75`, `0x18014b1a0`).

/// `ncalrpc` endpoint apps connect to.
pub const ENDPOINT: &str = "Magellan3DController";

/// Interface UUID 59147ae0-7eae-11d3-b7f8-0800690f904a, version 1.0.
pub const INTERFACE: u128 = 0x59147ae0_7eae_11d3_b7f8_0800690f904a;
/// NDR transfer syntax 8a885d04-1ceb-11c9-9fe8-08002b104860, version 2.0.
pub const NDR: u128 = 0x8a885d04_1ceb_11c9_9fe8_08002b104860;

/// Endpoint of the driver of one login session (`%.2d%s`, broker
/// `0x140006680`).
pub fn session_endpoint(base: &str, session: u32) -> String {
    format!("{session:02}{base}")
}

/// Procedure numbers. All parameters are little-endian NDR.
pub mod procedure {
    /// → u32 motion, button press, button release and command message ids.
    pub const EVENT_TYPES: u32 = 0;
    /// → u32 driver window.
    pub const DRIVER_WINDOW: u32 = 1;
    /// u32 wParam, u32 lParam → nothing; posts a `CommandEvent`.
    pub const INFO_WINDOW: u32 = 2;
    /// → i16\[6\], the last motion sample with Tz and Rz negated, unscaled.
    pub const MOTION_DATA: u32 = 3;
    /// u32 x, y, z → u32 [`protection`](super::protection).
    pub const PROTECTION: u32 = 4;
    /// Number of procedures.
    pub const COUNT: u32 = 5;

    /// Size of the parameters a procedure takes and returns.
    pub fn sizes(procedure: u32) -> Option<(usize, usize)> {
        Some(match procedure {
            EVENT_TYPES => (0, 16),
            DRIVER_WINDOW => (0, 4),
            INFO_WINDOW => (8, 0),
            MOTION_DATA => (0, 12),
            PROTECTION => (12, 4),
            _ => return None,
        })
    }
}

/// [`user_magic`] when the user name is not available (`0x180002830`).
pub const NO_USER_MAGIC: u32 = 0xAB42_FE12;

/// Number both sides derive from the ANSI user name (`0x180002830`).
pub fn user_magic(name: &[u8]) -> u32 {
    name.iter().enumerate().fold(0, |sum: u32, (i, &c)| {
        sum.wrapping_add((c as i8 as u32) << (i & 31))
    })
}

/// Answer to an app's challenge (mwmtrans `0x180002a20`). CATIA does not
/// use the mouse unless it gets the answer it expects.
pub fn protection(x: u32, y: u32, z: u32, magic: u32) -> u32 {
    let pick = |c: bool, a: u32, b: u32| if c { a } else { b };
    let terms = [
        !pick(y & 0x4488_1111 != 0, y, z),
        z.wrapping_add(0xB4B3_6364)
            .wrapping_add(magic)
            .wrapping_mul(y),
        x.wrapping_mul(0x2AB2_3847)
            .wrapping_add(1)
            .wrapping_add(magic)
            .wrapping_mul(x),
        pick(x & 0x3450_5830 != 0, 0x23AB_2948, 0x7FE4_4238),
        pick(z & 0xFF00_FF00 != 0, 0xABEF_8937, 0x4478_7434),
        z.wrapping_mul(0xAEBC_6938),
        ((x as i32) >> 7) as u32,
        0xFF37_3974,
        if y & 0x0110_0001 != 0 {
            y.wrapping_mul(magic)
        } else {
            x.wrapping_mul(y).wrapping_mul(z)
        },
        pick(x & 0x1248_1248 != 0, !magic, magic),
    ];
    terms.into_iter().fold(0, u32::wrapping_add)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The check as CATIA computes it: `CATVisFoundation.dll` `0x18014b1a0`.
    /// Written with other intermediate terms than the driver's, so it checks
    /// the reading of both.
    fn catia(x: i32, y: i32, z: i32, m: i32) -> i32 {
        let w = |v: i64| v as i32;
        let u19 = if x & 0x1248_1248 == 0 { m } else { !m };
        let u5 = if y & 0x4488_1111 == 0 { z } else { y };
        let i7 = if y & 0x0110_0001 == 0 {
            z.wrapping_mul(y).wrapping_mul(x)
        } else {
            m.wrapping_mul(y)
        };
        let i9 = if x & 0x3450_5830 != 0 {
            0x23AB_2948
        } else {
            0x7FE4_4238
        };
        let i12 = if w(i64::from(z) & 0xFF00_FF00) != 0 {
            -0x5410_76C9
        } else {
            0x4478_7434
        };
        (x >> 7)
            .wrapping_add(y.wrapping_add(x).wrapping_mul(m))
            .wrapping_add(x.wrapping_mul(0x2AB2_3847).wrapping_add(1).wrapping_mul(x))
            .wrapping_add(i9)
            .wrapping_add(i12)
            .wrapping_add(y.wrapping_mul(-0x4B4C_9C9C))
            .wrapping_add(z.wrapping_mul(-0x5143_96C8))
            .wrapping_add(-0xC8_C68C)
            .wrapping_add(!u5)
            .wrapping_add(z.wrapping_mul(y))
            .wrapping_add(u19)
            .wrapping_add(i7)
    }

    #[test]
    fn catia_accepts_the_answer() {
        let mut v = 0x1234_5678u32;
        let mut next = || {
            v = v.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            v ^ v >> 13
        };
        for _ in 0..10_000 {
            // Some with few bits set, to take every branch.
            let (x, y, z, m) = (next(), next() & next() & next(), next() & next(), next());
            let z = if x & 7 == 0 { z & 0xFF } else { z };
            assert_eq!(
                protection(x, y, z, m) as i32,
                catia(x as i32, y as i32, z as i32, m as i32)
            );
        }
    }

    #[test]
    fn names() {
        assert_eq!(session_endpoint(ENDPOINT, 1), "01Magellan3DController");
        assert_eq!(session_endpoint(ENDPOINT, 12), "12Magellan3DController");
        assert_eq!(user_magic(b"ab"), 97 + 98 * 2);
        // Characters are signed, and the shift wraps after 32.
        assert_eq!(user_magic(&[0xFF]), u32::MAX);
        let mut long = [0; 33];
        long[32] = 1;
        assert_eq!(user_magic(&long), 1);
    }
}
