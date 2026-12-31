//! `SiSync*`: reading and changing the server's settings (spec §7).
//!
//! Provenance (siappdll x64 4.3.26171.3006): set `0x180023160`, get
//! `0x180022e20`, items in `0x180049660..0x180049d10`.

use tidy3dmouse_spw_proto::sync::{HEADER_SIZE, Opcode, STATUS_BUFFER_TOO_SMALL};
use tidy3dmouse_spw_proto::{Command, Writer};

use crate::client::{State, err, spw_error};
use crate::ipc::code;

/// A failed get: the `SpwErrorVal` code and, for [`err::TOO_SMALL`], the
/// packet size needed.
pub struct GetError {
    pub code: i32,
    pub size: u32,
}

impl From<i32> for GetError {
    fn from(code: i32) -> Self {
        Self { code, size: 0 }
    }
}

impl State {
    fn sync_packet(&self, i: usize, size: usize, op: Opcode, item: u32, args: &[u8]) -> Vec<u8> {
        let mut w = Writer::new();
        w.u32(size as u32)
            .u32(self.conns[i].hash)
            .u32(op as u32)
            .u32(item)
            .bytes(args)
            .bytes(&vec![0; size.saturating_sub(HEADER_SIZE + args.len())]);
        self.payload(i, &w.into_bytes())
    }

    /// Sends a command or a new value.
    pub fn sync_send(&self, id: usize, op: Opcode, item: u32, args: &[u8]) -> Result<(), i32> {
        let i = self.find(id)?;
        let packet = self.sync_packet(i, HEADER_SIZE + args.len(), op, item, args);
        self.ready()?
            .send(Command::SyncSet as u32, &packet)
            .map_err(spw_error)
    }

    /// Reads an item. `size` is the packet size to send, `cap` the largest
    /// packet to accept. Returns the whole reply packet.
    pub fn sync_get(
        &self,
        id: usize,
        item: u32,
        args: &[u8],
        size: usize,
        cap: usize,
    ) -> Result<Vec<u8>, GetError> {
        let i = self.find(id)?;
        let mut request = self.sync_packet(i, size, Opcode::Get, item, args);
        // The stock DLL sends its reply buffer, so the request is at least
        // that long.
        request.resize(request.len().max(cap + 4), 0);
        let reply = self
            .ready()?
            .call(Command::SyncGet as u32, &request, cap + 4)
            .map_err(|f| match f.code {
                code::BAD_LENGTH if f.len > 4 => GetError {
                    code: err::TOO_SMALL,
                    size: f.len - 4,
                },
                _ => spw_error(f).into(),
            })?;
        let u32_at = |at: usize| {
            reply
                .get(at..at + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .ok_or(GetError::from(err::INTERNAL))
        };
        match u32_at(0)? as i32 {
            0 => {
                let size = u32_at(4)?;
                if size as usize > cap {
                    return Err(GetError {
                        code: err::TOO_SMALL,
                        size,
                    });
                }
                reply
                    .get(4..4 + size as usize)
                    .map(<[u8]>::to_vec)
                    .ok_or(err::INTERNAL.into())
            }
            STATUS_BUFFER_TOO_SMALL if reply.len() == 8 => Err(GetError {
                code: err::TOO_SMALL,
                size: u32_at(4)?,
            }),
            status => Err(status.into()),
        }
    }
}

/// The exported functions.
pub mod exports {
    use tidy3dmouse_spw_proto::Writer;
    use tidy3dmouse_spw_proto::names::MAX_PAYLOAD;
    use tidy3dmouse_spw_proto::sync::{HEADER_SIZE, Opcode, client_hash_code, item};
    use windows_sys::Win32::System::ProcessStatus::K32GetModuleBaseNameA;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    use super::GetError;
    use crate::client::{err, lock};
    use crate::exports::{done, export};
    use crate::types::Ptr;

    fn put(h: usize, op: Opcode, item: u32, args: &[u8]) -> i32 {
        done(lock().sync_send(h, op, item, args))
    }

    /// Reads the `N` bytes at `at` of an item with fixed size.
    fn get<const N: usize>(
        h: usize,
        item: u32,
        args: &[u8],
        at: usize,
        store: impl FnOnce([u8; N]),
    ) -> i32 {
        // 0x18, or 0x28 for the orientation.
        let cap = (at + N).max(0x18);
        let r = lock().sync_get(h, item, args, HEADER_SIZE + args.len(), cap);
        done(r.map_err(|e| e.code).and_then(|p| {
            let v = p.get(at..).and_then(<[u8]>::first_chunk::<N>);
            store(*v.ok_or(err::INTERNAL)?);
            Ok(())
        }))
    }

    fn get_u32(h: usize, item: u32, args: &[u8], at: usize, out: Ptr<u32>) -> i32 {
        if out.is_null() {
            return err::BAD_VALUE;
        }
        get(h, item, args, at, |v| out.set(u32::from_le_bytes(v)))
    }

    /// Where a string item keeps its string.
    struct Layout {
        /// Offset in the packet.
        at: usize,
        /// Size of the packet without the characters.
        slack: usize,
        /// Whether `*cap` becomes the length returned.
        update: bool,
    }

    /// Reads a string into `out`, which has room for `*cap` characters.
    /// Returns the packet.
    fn get_string(
        h: usize,
        item: u32,
        args: &[u8],
        layout: &Layout,
        out: Ptr<u16>,
        cap: Ptr<u32>,
    ) -> Result<Vec<u8>, i32> {
        let room = cap.get().unwrap_or(0) as usize;
        if out.is_null() || room == 0 {
            return Err(err::BAD_VALUE);
        }
        // An absurd capacity is cut to what one exchange can carry.
        let size = (room.min(MAX_PAYLOAD as usize / 2 - 0x20)) * 2 + layout.slack;
        let chars = |size: usize| (size.saturating_sub(layout.slack) / 2) as u32;
        let reply = lock().sync_get(h, item, args, size, size);
        match reply {
            Ok(p) => {
                let mut s: Vec<u16> = p
                    .get(layout.at..)
                    .ok_or(err::INTERNAL)?
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&c| c != 0)
                    .take(room - 1)
                    .collect();
                s.push(0);
                out.set_all(&s);
                if layout.update {
                    cap.set(chars(p.len()));
                }
                Ok(p)
            }
            Err(GetError { code, size }) => {
                if code == err::TOO_SMALL {
                    cap.set(chars(size as usize));
                }
                Err(code)
            }
        }
    }

    fn words(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// Sends `head` and the string with its NUL, plus the two spare bytes
    /// every stock string packet has. The string must not be null, nor
    /// empty if `filled`.
    fn put_wide(h: usize, op: Opcode, item: u32, head: &[u32], s: Ptr<u16>, filled: bool) -> i32 {
        let Some(s) = s.string().filter(|s| !(filled && s.is_empty())) else {
            return err::BAD_VALUE;
        };
        let mut w = Writer::new();
        w.bytes(&words(head));
        for c in s.iter().chain([&0]) {
            w.u16(*c);
        }
        w.u16(0);
        put(h, op, item, &w.into_bytes())
    }

    /// Writes `s` at `at` of a packet's arguments, cut to `max` characters
    /// with the NUL.
    fn put_string(args: &mut [u8], at: usize, s: &[u16], max: usize) {
        for (i, c) in s.iter().take(max - 1).chain([&0]).enumerate() {
            args[at + 2 * i..][..2].copy_from_slice(&c.to_le_bytes());
        }
    }

    /// The 0x1F4-byte assignment struct `SiSyncSetButtonAssignmentV3DKey`
    /// takes by value.
    #[repr(C)]
    #[derive(Debug, Clone, Copy)]
    pub struct V3dkAssignment(pub [u32; 0x1F4 / 4]);

    use Opcode::{Command as Cmd, Set};

    export! {
        /// Asks the server for a sync query.
        fn SiSyncSendQuery(h: usize) -> i32 {
            let mut name = [0u8; 260];
            // SAFETY: `name` has the size passed; null means the exe.
            unsafe {
                K32GetModuleBaseNameA(
                    GetCurrentProcess(),
                    std::ptr::null_mut(),
                    name.as_mut_ptr(),
                    name.len() as u32,
                );
            }
            let mut s = lock();
            done(s.find(h).and_then(|i| {
                s.conns[i].hash = client_hash_code(&name, s.conns[i].params.hwnd as u32);
                s.sync_send(h, Cmd, item::QUERY, &[])
            }))
        }

        fn SiSyncGetVersion(h: usize, major: Ptr<u32>, minor: Ptr<u32>) -> i32 {
            if major.is_null() || minor.is_null() {
                return err::BAD_VALUE;
            }
            get(h, item::VERSION, &[], 0x10, |v| {
                let v = u64::from_le_bytes(v);
                major.set(v as u32);
                minor.set((v >> 32) as u32);
            })
        }

        fn SiSyncGetNumberOfFunctions(h: usize, n: Ptr<u32>) -> i32 {
            get_u32(h, item::NUM_FUNCTIONS, &[], 0x10, n)
        }

        fn SiSyncGetFunction(
            h: usize, index: u32, number: Ptr<u32>, name: Ptr<u16>, cap: Ptr<u32>
        ) -> i32 {
            if index == 0 {
                return err::BAD_VALUE;
            }
            let layout = Layout { at: 0x18, slack: 0x1A, update: true };
            let r = get_string(h, item::FUNCTION, &words(&[index]), &layout, name, cap);
            done(r.map(|p| {
                if let Some(v) = p.get(0x14..).and_then(<[u8]>::first_chunk) {
                    number.set(u32::from_le_bytes(*v));
                }
            }))
        }

        fn SiSyncGetButtonAssignment(h: usize, button: u32, function: Ptr<u32>) -> i32 {
            get_u32(h, item::BUTTON_ASSIGNMENT, &words(&[button]), 0x14, function)
        }

        fn SiSyncSetButtonAssignment(h: usize, button: u32, function: u32) -> i32 {
            put(h, Set, item::BUTTON_ASSIGNMENT, &words(&[button, function]))
        }

        fn SiSyncSetButtonAssignmentAbsolute(h: usize, button: u32, function: u32) -> i32 {
            put(h, Set, item::BUTTON_ASSIGNMENT_ABSOLUTE, &words(&[button, function]))
        }

        fn SiSyncSetButtonName(h: usize, button: u32, name: Ptr<u16>) -> i32 {
            put_wide(h, Set, item::BUTTON_NAME, &[button], name, false)
        }

        fn SiSyncGetAxisLabel(h: usize, axis: u32, label: Ptr<u16>, cap: Ptr<u32>) -> i32 {
            if !(1..=6).contains(&axis) {
                return err::BAD_VALUE;
            }
            let layout = Layout { at: 0x14, slack: 0x16, update: true };
            done(get_string(h, item::AXIS_LABEL, &words(&[axis]), &layout, label, cap).map(drop))
        }

        fn SiSyncSetAxisLabel(h: usize, axis: u32, label: Ptr<u16>) -> i32 {
            if !(1..=6).contains(&axis) {
                return err::BAD_VALUE;
            }
            put_wide(h, Set, item::AXIS_LABEL, &[axis], label, false)
        }

        fn SiSyncGetOrientation(h: usize, axes: Ptr<u32>) -> i32 {
            if axes.is_null() {
                return err::BAD_VALUE;
            }
            get::<24>(h, item::ORIENTATION, &[], 0x10, |v| axes.cast::<u8>().set_all(&v))
        }

        fn SiSyncSetOrientation(h: usize, axes: Ptr<u32>) -> i32 {
            if axes.is_null() {
                return err::BAD_VALUE;
            }
            put(h, Set, item::ORIENTATION, &words(&axes.get_n(6)))
        }

        fn SiSyncGetFilter(h: usize, filter: u32, value: Ptr<u32>) -> i32 {
            if !(1..=3).contains(&filter) {
                return err::BAD_VALUE;
            }
            get_u32(h, item::FILTER, &words(&[filter]), 0x14, value)
        }

        fn SiSyncSetFilter(h: usize, filter: u32, value: u32) -> i32 {
            if !(1..=3).contains(&filter) {
                return err::BAD_VALUE;
            }
            put(h, Set, item::FILTER, &words(&[filter, value]))
        }

        fn SiSyncGetAxesState(h: usize, state: Ptr<u32>) -> i32 {
            get_u32(h, item::AXES_STATE, &[], 0x10, state)
        }

        fn SiSyncSetAxesState(h: usize, state: u32) -> i32 {
            if state > 0x3F {
                return err::BAD_VALUE;
            }
            put(h, Set, item::AXES_STATE, &words(&[state]))
        }

        fn SiSyncSetInfoLine(h: usize, duration: u32, text: Ptr<u16>) -> i32 {
            put_wide(h, Set, item::INFO_LINE, &[duration], text, false)
        }

        fn SiSyncInvokeAbsoluteFunction(h: usize, function: u32) -> i32 {
            if !(0xC..=0xCD).contains(&function) {
                return err::BAD_VALUE;
            }
            put(h, Cmd, item::INVOKE_ABSOLUTE_FUNCTION, &words(&[function]))
        }

        fn SiSyncSetButtonState(h: usize, button: u32, state: u32) -> i32 {
            if button == 0 {
                return err::BAD_VALUE;
            }
            put(h, Set, item::BUTTON_STATE, &words(&[button, state]))
        }

        fn SiSyncSuspendFileWriting(h: usize) -> i32 {
            put(h, Cmd, item::FILE_WRITING, &words(&[1]))
        }

        fn SiSyncResumeFileWriting(h: usize) -> i32 {
            put(h, Cmd, item::FILE_WRITING, &words(&[0]))
        }

        fn SiSyncInvokeActionID(h: usize, sync_id: u32, flags: u32, id: Ptr<u16>) -> i32 {
            if sync_id == 0 {
                return err::BAD_VALUE;
            }
            put_wide(h, Cmd, item::INVOKE_ACTION_ID, &[flags], id, true)
        }

        fn SiSyncInvokeActionIDArg(
            h: usize, sync_id: u32, flags: u32, id: Ptr<u16>, arg: Ptr<u16>
        ) -> i32 {
            match (id.string(), arg.string()) {
                (Some(id), Some(arg)) if !id.is_empty() && sync_id != 0 => {
                    let mut args = vec![0; arg.len() * 2 + 0x108];
                    args[..4].copy_from_slice(&flags.to_le_bytes());
                    put_string(&mut args, 4, &id, 0x80);
                    put_string(&mut args, 0x104, &arg, arg.len() + 1);
                    put(h, Cmd, item::INVOKE_ACTION_ID_WITH_ARG, &args)
                }
                _ => err::BAD_VALUE,
            }
        }

        fn SiSyncCreateButtonBank(h: usize, name: Ptr<u16>) -> i32 {
            put_wide(h, Cmd, item::CREATE_BUTTON_BANK, &[], name, true)
        }

        fn SiSyncDeleteButtonBank(h: usize, name: Ptr<u16>) -> i32 {
            put_wide(h, Cmd, item::DELETE_BUTTON_BANK, &[], name, true)
        }

        fn SiSyncSetCurrentButtonBank(h: usize, name: Ptr<u16>) -> i32 {
            put_wide(h, Set, item::CURRENT_BANK, &[], name, true)
        }

        fn SiSyncSetCurrentButtonBankGroup(h: usize, group: Ptr<u16>, bank: Ptr<u16>) -> i32 {
            match (group.string(), bank.string()) {
                (Some(group), Some(bank)) if !group.is_empty() => {
                    let mut args = vec![0; bank.len() * 2 + 0x204];
                    put_string(&mut args, 0, &group, 0x80);
                    put_string(&mut args, 0x100, &bank, bank.len() + 1);
                    put(h, Set, item::SET_CURRENT_BANK_GROUP, &args)
                }
                _ => err::BAD_VALUE,
            }
        }

        fn SiSyncPreviousButtonBank(h: usize) -> i32 {
            put(h, Cmd, item::PREVIOUS_BANK, &[])
        }

        fn SiSyncNextButtonBank(h: usize) -> i32 {
            put(h, Cmd, item::NEXT_BANK, &[])
        }

        fn SiSyncGetCurrentButtonBank(h: usize, name: Ptr<u16>, cap: Ptr<u32>) -> i32 {
            let args = words(&[0, cap.get().unwrap_or(0)]);
            let layout = Layout { at: 0x10, slack: 0x18, update: false };
            done(get_string(h, item::CURRENT_BANK, &args, &layout, name, cap).map(drop))
        }

        fn SiSyncSetSyncID(h: usize, id: u32) -> i32 {
            done(lock().set_sync_id(h, id))
        }

        fn SiSyncSetGrabSyncID(h: usize, id: u32) -> i32 {
            done(lock().set_grab_sync_id(h, id))
        }

        fn SiSyncSetButtonAssignmentV3DKey(
            h: usize, button: u32, assignment: V3dkAssignment
        ) -> i32 {
            let mut args = words(&[button]);
            args.extend(words(&assignment.0));
            put(h, Set, item::BUTTON_ASSIGNMENT_V3DKEY, &args)
        }

        fn SiSyncSetTarget(
            h: usize, a: u32, b: u32, c: u32, d: u32, s: Ptr<u16>, t: Ptr<u16>
        ) -> i32 {
            let (Some(s), Some(t)) = (s.string(), t.string()) else {
                return err::BAD_VALUE;
            };
            let mut args = words(&[a, b, c, d]);
            args.resize(0x210, 0);
            put_string(&mut args, 0x10, &s, 0x80);
            put_string(&mut args, 0x110, &t, 0x80);
            put(h, Set, item::SET_TARGET, &args)
        }

        fn SiSyncGetLEDIntensityOverall(h: usize, v: Ptr<u32>) -> i32 {
            get_u32(h, item::LED_INTENSITY, &[], 0x10, v)
        }

        fn SiSyncSetLEDIntensityOverall(h: usize, v: f32) -> i32 {
            put(h, Set, item::LED_INTENSITY, &words(&[v.to_bits()]))
        }

        fn SiSyncGetLCDBacklightIntensityOverall(h: usize, v: Ptr<u32>) -> i32 {
            get_u32(h, item::LCD_BACKLIGHT_INTENSITY, &[], 0x10, v)
        }

        fn SiSyncSetLCDBacklightIntensityOverall(h: usize, v: f32) -> i32 {
            put(h, Set, item::LCD_BACKLIGHT_INTENSITY, &words(&[v.to_bits()]))
        }
    }

    macro_rules! scales {
        ($($get:ident $set:ident $item:ident)*) => {
            export! { $(
                fn $get(h: usize, scale: Ptr<u32>) -> i32 {
                    get_u32(h, item::$item, &[], 0x10, scale)
                }
                fn $set(h: usize, scale: f32) -> i32 {
                    put(h, Set, item::$item, &scale.to_le_bytes())
                }
            )* }
        };
    }
    scales! {
        SiSyncGetScaleOverall SiSyncSetScaleOverall SCALE_OVERALL
        SiSyncGetScaleTx SiSyncSetScaleTx SCALE_TX
        SiSyncGetScaleTy SiSyncSetScaleTy SCALE_TY
        SiSyncGetScaleTz SiSyncSetScaleTz SCALE_TZ
        SiSyncGetScaleRx SiSyncSetScaleRx SCALE_RX
        SiSyncGetScaleRy SiSyncSetScaleRy SCALE_RY
        SiSyncGetScaleRz SiSyncSetScaleRz SCALE_RZ
    }
}
