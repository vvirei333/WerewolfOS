#![no_std]
#![no_main]

//! EL0 binder broker.
//!
//! Owns the uapi codec, the handle table and the AOSP context manager. It
//! serves two transports:
//!
//! - `Kind::Binder` frames over native IPC (client passes a write buffer,
//!   receives a read buffer);
//! - the kernel's generic port, which `/dev/binder` uses for `BINDER_WRITE_READ`
//!   bytes. The kernel never looks inside them.
//!
//! It also registers `android.echo` on handle 1 so a probe can exercise
//! `getService` plus a transaction without any HAL.

#[path = "../ipc.rs"]
mod ipc;
#[path = "../syscall.rs"]
mod syscall;

use core::panic::PanicInfo;

use android_proto::aosp::{
    write_service_reply, Name, ParcelReader, ParcelWriter, ADD_SERVICE, CHECK_SERVICE,
    CHECK_SERVICE2, GET_SERVICE, GET_SERVICE2, GET_SERVICE_DEBUG_INFO, LIST_SERVICES_CALL,
    GET_CONNECTION_INFO, GET_DECLARED_INSTANCES, GET_UPDATABLE_NAMES, REGISTER_CLIENT_CALLBACK,
    REGISTER_FOR_NOTIFICATIONS, TRY_UNREGISTER_SERVICE, UNREGISTER_FOR_NOTIFICATIONS,
    UPDATABLE_VIA_APEX,
};
use android_proto::binder_uapi::{
    Command, ReadWriter, TransactionData, WriteCursor, BC_CLEAR_DEATH_NOTIFICATION, BC_REPLY,
    BC_REQUEST_DEATH_NOTIFICATION, BC_TRANSACTION, BR_ACQUIRE, BR_DEAD_BINDER, BR_INCREFS, BR_NOOP,
    BR_REPLY, BR_TRANSACTION, BR_TRANSACTION_COMPLETE, FLAT_TYPE_BINDER, TF_ONE_WAY,
};
use android_proto::broker::{Broker, Handler};
use android_proto::{Kind, Reassembler};

const SERVICE_NAME: &str = "binder.broker";
const ECHO_HANDLE: u32 = 1;
/// Per-transaction console tracing. Off: every binder transaction used to
/// print several lines, which is both a large TCG slowdown and makes the
/// serial log unreadable next to kernel diagnostics.
const TRACE: bool = false;
/// The kernel port buffer is larger than the framed transport; broker replies
/// still fit `MAX_PAYLOAD`.
const PORT_BUFFER: usize = 320 * 1024;

fn echo(_cookie: u64, _code: u32, input: &[u8], output: &mut [u8]) -> usize {
    let len = input.len().min(output.len());
    output[..len].copy_from_slice(&input[..len]);
    len
}

/// End-to-end context-manager check: a real uapi `BC_TRANSACTION` to handle 0
/// asking for `android.echo`, parsed back as a `BR_REPLY` with a handle.
fn selftest(broker: &mut Broker) -> bool {
    let Some(descriptor) = Name::from_ascii(b"android.os.IServiceManager") else {
        return false;
    };
    let Some(service) = Name::from_ascii(b"android.echo") else {
        return false;
    };
    let mut parcel = [0_u8; 96];
    let mut writer = ParcelWriter::new(&mut parcel);
    if writer.write_string16(&descriptor).is_none() || writer.write_string16(&service).is_none() {
        return false;
    }
    let parcel_len = writer.len();

    let mut write = [0_u8; 192];
    write[0..4].copy_from_slice(&BC_TRANSACTION.to_le_bytes());
    let txn = TransactionData {
        target: 0,
        code: GET_SERVICE,
        data_size: parcel_len as u64,
        ..Default::default()
    };
    write[4..68].copy_from_slice(&txn.encode());
    write[68..68 + parcel_len].copy_from_slice(&parcel[..parcel_len]);

    let mut read = [0_u8; 192];
    let Ok(used) = broker.write_read(&write[..68 + parcel_len], &mut read) else {
        return false;
    };
    if used < 80
        || u32::from_le_bytes(read[0..4].try_into().unwrap()) != BR_TRANSACTION_COMPLETE
        || u32::from_le_bytes(read[4..8].try_into().unwrap()) != BR_REPLY
    {
        return false;
    }
    let Some(reply) = TransactionData::decode(&read[8..72]) else {
        return false;
    };
    let parcel = &read[72..72 + reply.data_size as usize];
    u32::from_le_bytes(parcel[0..4].try_into().unwrap()) == 3
        && u64::from_le_bytes(parcel[8..16].try_into().unwrap()) == u64::from(ECHO_HANDLE)
}


const MAX_LOCAL_NODES: usize = 1024;
const LOCAL_NAME_UNITS: usize = 128;
/// First broker handle used for nodes registered by real processes. Handles
/// are indices into libbinder's `ProcessState` handle table, so they must be
/// small and dense: the driver hands out 1, 2, 3, ... and a client resizes its
/// table to `handle + 1` entries on first use. A "private" range such as
/// `0x4000_0000` made every client reserve (and touch) gigabytes of vector.
/// Handle 0 is the context manager itself.
const FIRST_LOCAL_HANDLE: u32 = 1;
/// `IBinder::INTERFACE_TRANSACTION`: a client asks a proxy which interface the
/// remote object implements. NDK `associateClass` refuses a binder whose reply
/// does not match, so every synthetic node answers it with its descriptor.
const INTERFACE_TRANSACTION: u32 = 0x5f4e_5446;
const DESCRIPTOR_UNITS: usize = 48;

/// `ISurfaceComposer` transaction codes (declaration order in the AIDL).
/// The display stack has no SurfaceFlinger in this image, so the broker
/// answers the calls DisplayManagerService needs to create a default display.
const SC_CREATE_DISPLAY_EVENT_CONNECTION: u32 = 2;
const SC_GET_PHYSICAL_DISPLAY_IDS: u32 = 6;
const SC_GET_PHYSICAL_DISPLAY_TOKEN: u32 = 7;
const SC_GET_STATIC_DISPLAY_INFO: u32 = 12;
const SC_GET_DYNAMIC_DISPLAY_INFO_FROM_ID: u32 = 13;
const SC_GET_BOOT_DISPLAY_MODE_SUPPORT: u32 = 19;
const SC_GET_HDR_OUTPUT_CONVERSION_SUPPORT: u32 = 22;
const SC_GET_COMPOSITION_PREFERENCE: u32 = 34;
const SC_GET_DESIRED_DISPLAY_MODE_SPECS: u32 = 49;
const SC_GET_OVERLAY_SUPPORT: u32 = 70;
const SC_DISPLAY_ID: i64 = 1;
/// `IServiceManager.isDeclared` (declaration order after tryUnregisterService).
const IS_DECLARED: u32 = 9;
const MAX_PENDING: usize = 1024;
const MAX_AWAIT: usize = 64;
const QCAP: usize = 320 * 1024;
const QSLOTS: usize = 8;
// Large parcel scratch lives in anonymous mappings instead of .bss: the
// native Silver ELF loader maps an 8 MiB image window, and the 1 MiB queue
// slots plus scratch buffers are ~22 MiB if statically sized. bindApplication
// carries kilobytes of ApplicationInfo, so the scratch is kept off the small
// Silver task stack too.
static mut SCRATCH_PAYLOAD: *mut [u8; QCAP] = core::ptr::null_mut();
static mut SCRATCH_OFFSETS: *mut [u8; QCAP] = core::ptr::null_mut();
static mut SCRATCH_OUT: *mut [u8; QCAP] = core::ptr::null_mut();
/// `BR_INCREFS`/`BR_ACQUIRE` notifications for binders the sender hands out in
/// the current transaction/reply; returned in the sender's own ioctl reply
/// before its completion command so the owner's object is refcounted while
/// the caller's Parcel is still alive.
static mut SCRATCH_REFS: *mut [u8; QCAP] = core::ptr::null_mut();
/// Bring-up diagnostic: start logging binding traffic once the first Java app
/// appears, to locate app/system_server stalls.
static mut APP_TRACE: bool = false;
static mut PORT_REQUEST: *mut [u8; PORT_BUFFER] = core::ptr::null_mut();

unsafe fn scratch_payload() -> &'static mut [u8; QCAP] {
    &mut *SCRATCH_PAYLOAD
}
unsafe fn scratch_offsets() -> &'static mut [u8; QCAP] {
    &mut *SCRATCH_OFFSETS
}
unsafe fn scratch_out() -> &'static mut [u8; QCAP] {
    &mut *SCRATCH_OUT
}
unsafe fn scratch_refs() -> &'static mut [u8; QCAP] {
    &mut *SCRATCH_REFS
}
unsafe fn port_request() -> &'static mut [u8; PORT_BUFFER] {
    &mut *PORT_REQUEST
}

/// Allocates one zeroed anonymous mapping and returns it typed. `mmap(2)`
/// zeroes native mappings; the broker only needs the memory for its lifetime.
fn map_big<T>() -> *mut T {
    let size = core::mem::size_of::<T>();
    match syscall::mmap(0, size, syscall::PROT_READ | syscall::PROT_WRITE) {
        Some(address) => address as *mut T,
        None => {
            syscall::print("BINDERD: mmap failed\r\n");
            syscall::exit()
        }
    }
}

#[derive(Copy, Clone)]
struct LocalNode {
    used: bool,
    units: [u16; LOCAL_NAME_UNITS],
    len: usize,
    handle: u32,
    owner: u64,
    /// The owner's weakref pointer (`flat_binder_object.binder`).
    binder: u64,
    /// The owner's BBinder pointer (`flat_binder_object.cookie`); BR_TRANSACTION
    /// needs both: target.ptr = weakref and cookie = BBinder*.
    cookie: u64,
    /// AIDL interface this synthetic node implements (owner 0 nodes only).
    descriptor: [u8; DESCRIPTOR_UNITS],
    descriptor_len: usize,
    /// The owner process exited; the handle now resolves to a dead object.
    dead: bool,
}

const EMPTY_NODE: LocalNode = LocalNode {
    used: false,
    units: [0; LOCAL_NAME_UNITS],
    len: 0,
    handle: 0,
    owner: 0,
    binder: 0,
    cookie: 0,
    descriptor: [0; DESCRIPTOR_UNITS],
    descriptor_len: 0,
    dead: false,
};

#[derive(Copy, Clone)]
struct Queued {
    used: bool,
    task: u64,
    /// Index into `awaits` for a forwarded synchronous transaction, or 0xff
    /// for a reference notification / oneway delivery.
    await_slot: u8,
    len: usize,
    bytes: [u8; QCAP],
}

const EMPTY_QUEUED: Queued = Queued {
    used: false,
    task: 0,
    // Zero so the static Router lives in .bss instead of a ~17 MiB
    // pre-initialized ELF data segment; queue_put always sets await_slot.
    await_slot: 0,
    len: 0,
    bytes: [0; QCAP],
};

#[derive(Copy, Clone)]
struct Awaiting {
    used: bool,
    client: u64,
    owner: u64,
    /// Kernel task id of the owner binder thread that received the request.
    /// Used to match concurrent BC_REPLY messages from the same process.
    server_tid: u64,
    handle: u32,
}

const EMPTY_AWAIT: Awaiting = Awaiting {
    used: false,
    client: 0,
    owner: 0,
    server_tid: 0,
    handle: 0,
};

#[derive(Copy, Clone)]
struct PendingSlot {
    thread: u64,
    tgid: u64,
    seq: u64,
    wait_reply: bool,
}

const EMPTY_PENDING: PendingSlot = PendingSlot {
    thread: 0,
    tgid: 0,
    seq: 0,
    wait_reply: false,
};

/// One `BC_REQUEST_DEATH_NOTIFICATION` registration. `cookie` is the libbinder
/// `BpBinder*` pointer echoed back in `BR_DEAD_BINDER`.
#[derive(Copy, Clone)]
struct DeathSub {
    used: bool,
    recipient: u64,
    owner: u64,
    handle: u32,
    cookie: u64,
}

const EMPTY_DEATH: DeathSub = DeathSub {
    used: false,
    recipient: 0,
    owner: 0,
    handle: 0,
    cookie: 0,
};

/// Delivery state for real processes. A context-manager registration turns a
/// local BBinder pointer into a broker handle; a transaction to that handle is
/// forwarded to the owner's parked looper read, and its `BC_REPLY` is routed
/// back to the client that is waiting.
struct Router {
    nodes: [LocalNode; MAX_LOCAL_NODES],
    next_handle: u32,
    /// Parked kernel-port reads, one per thread. `thread` is the exact task
    /// id for reply routing; `tgid` groups all threads of a process so a
    /// transaction to a service registered by one thread wakes a looper on
    /// any thread of that process.
    pending: [PendingSlot; MAX_PENDING],
    awaits: [Awaiting; MAX_AWAIT],
    deaths: [DeathSub; 128],
    txq: [Queued; QSLOTS],
    repq: [Queued; QSLOTS],
    /// Handles of the synthetic event connection and the peer ends of the
    /// `BitTube` socket pairs handed to clients. The broker must keep its ends
    /// open: closing the writer makes the client's reader see EOF, and closing
    /// the reader makes a later write fail with EPIPE.
    event_connection: u32,
    bit_peers: [(u64, u64); 64],
    /// Owner process tgid for each BitTube connection made by
    /// `stealReceiveChannel`, used to route `requestNextVsync()` events.
    bit_owners: [u64; 64],
    bit_count: usize,
    vsync_count: u64,
    /// AIDL `IHealthInfoCallback` registered through the synthetic health
    /// HAL. The broker calls it after `update()`, exactly like a real HAL.
    health_cb_task: u64,
    health_cb_binder: u64,
    health_cb_cookie: u64,
    health_cb_valid: bool,
    /// Synthetic `android.gui.ISurfaceComposerClient` returned by
    /// `createConnection()`. WindowManager/InputFlinger need a non-null
    /// connection before they can register their window-infos listener.
    surface_client: u32,
    /// Opaque layer token returned from `ISurfaceComposerClient.createSurface`
    /// and the publisher returned from `addWindowInfosListener`.
    surface_layer: u32,
    window_infos_publisher: u32,
    next_buffer_id: u32,
}

impl Router {
    const fn new() -> Self {
        Self {
            nodes: [EMPTY_NODE; MAX_LOCAL_NODES],
            // First handle is assigned in main after BSS zeroing; keeping the
            // whole struct all-zero lets it live in .bss.
            next_handle: 0,
            pending: [EMPTY_PENDING; MAX_PENDING],
            awaits: [EMPTY_AWAIT; MAX_AWAIT],
            deaths: [EMPTY_DEATH; 128],
            txq: [EMPTY_QUEUED; QSLOTS],
            repq: [EMPTY_QUEUED; QSLOTS],
            event_connection: 0,
            bit_peers: [(0, 0); 64],
            bit_owners: [0; 64],
            bit_count: 0,
            vsync_count: 0,
            health_cb_task: 0,
            health_cb_binder: 0,
            health_cb_cookie: 0,
            health_cb_valid: false,
            surface_client: 0,
            surface_layer: 0,
            window_infos_publisher: 0,
            next_buffer_id: 0,
        }
    }

    /// Publishes a broker-owned service that does not forward to another
    /// process (owner 0). Used for `apexservice`: system_server blocks forever
    /// in ServiceManager.waitForService otherwise, because no apexd exists in
    /// this GSI.
    fn register_synthetic(&mut self, name: &[u8], handle: u32, descriptor: &[u8]) {
        let Some(name) = Name::from_ascii(name) else {
            return;
        };
        let units = name.units();
        let Some(slot) = self.nodes.iter_mut().find(|node| !node.used) else {
            return;
        };
        let len = units.len().min(LOCAL_NAME_UNITS);
        slot.used = true;
        slot.units[..len].copy_from_slice(&units[..len]);
        slot.len = len;
        slot.handle = handle;
        slot.owner = 0;
        slot.binder = 0;
        slot.cookie = 0;
        slot.dead = false;
        let dlen = descriptor.len().min(DESCRIPTOR_UNITS);
        slot.descriptor[..dlen].copy_from_slice(&descriptor[..dlen]);
        slot.descriptor_len = dlen;
    }

    /// Allocates the next broker handle. Synthetic nodes consume handles from
    /// the same dense space as registered services, so a client can keep both
    /// in one small `ProcessState` table and `INTERFACE_TRANSACTION` can find
    /// the node by handle.
    fn alloc_handle(&mut self) -> u32 {
        let handle = self.next_handle;
        self.next_handle = self.next_handle.wrapping_add(1).max(FIRST_LOCAL_HANDLE);
        handle
    }

    /// A blocking read arrived. The packed sender is `(tgid << 32) | tid`.
    /// A thread waiting for a synchronous reply only accepts `repq`; a binder
    /// looper thread accepts transactions queued for its process. Otherwise
    /// park the sequence until traffic arrives.
    fn on_empty_read(&mut self, sender: u64, seq: u64) -> bool {
        let tid = sender & 0xffff_ffff;
        let tgid = sender >> 32;
        let wait_reply = self.awaits.iter().any(|slot| slot.used && slot.client == tid);
        if tgid == 11 || tgid == 202 { dbg3(b"ER", tid, tgid, seq); }
        // A reply may arrive before the client parks its read (the await entry
        // is then already cleared); always check the per-thread reply queue.
        if let Some(index) = self.repq.iter().position(|q| q.used && q.task == tid) {
            let len = self.repq[index].len;
            self.repq[index].used = false;
            let ok = {
                let bytes = &self.repq[index].bytes[..len];
                syscall::port_reply(seq, bytes)
            };
            return ok;
        }
        if !wait_reply {
            if let Some(index) = self.txq.iter().position(|q| q.used && q.task == tgid) {
                let len = self.txq[index].len;
                let await_slot = self.txq[index].await_slot;
                self.txq[index].used = false;
                if await_slot != 0xff {
                    if let Some(slot) = self.awaits.get_mut(await_slot as usize) {
                        if slot.used && slot.server_tid == 0 {
                            slot.server_tid = tid;
                        }
                    }
                }
                let ok = {
                    let bytes = &self.txq[index].bytes[..len];
                    syscall::port_reply(seq, bytes)
                };
                return ok;
            }
        }
        if let Some(slot) = self.pending.iter_mut().find(|slot| slot.seq == 0) {
            *slot = PendingSlot {
                thread: tid,
                tgid,
                seq,
                wait_reply,
            };
        }
        true
    }

    fn deliver_tx(&mut self, tgid: u64, bytes: &[u8], await_slot: u8) -> bool {
        if tgid == 11 || tgid == 202 { dbg3(b"DTX", tgid, bytes.len() as u64, 0); }
        if let Some(pos) = self
            .pending
            .iter()
            .position(|slot| slot.seq != 0 && !slot.wait_reply && slot.tgid == tgid)
        {
            let seq = self.pending[pos].seq;
            let thread = self.pending[pos].thread;
            self.pending[pos] = EMPTY_PENDING;
            if await_slot != 0xff {
                if let Some(slot) = self.awaits.get_mut(await_slot as usize) {
                    if slot.used && slot.server_tid == 0 {
                        slot.server_tid = thread;
                    }
                }
            }
            return syscall::port_reply(seq, bytes);
        }
        queue_put(&mut self.txq, tgid, bytes, await_slot)
    }

    fn deliver_reply(&mut self, tid: u64, bytes: &[u8]) -> bool {
        if tid == 11 || tid == 56 || tid == 202 || tid == 210 { dbg3(b"DRP", tid, bytes.len() as u64, 0); }
        if let Some(slot) = self
            .pending
            .iter_mut()
            .find(|slot| slot.seq != 0 && slot.thread == tid)
        {
            let seq = slot.seq;
            *slot = EMPTY_PENDING;
            return syscall::port_reply(seq, bytes);
        }
        queue_put(&mut self.repq, tid, bytes, 0xff)
    }

    fn app_trace(&self) -> bool {
        unsafe { core::ptr::read(core::ptr::addr_of!(APP_TRACE)) }
    }

    fn start_app_trace(&self, sender_tgid: u64) {
        if sender_tgid == 200 {
            unsafe { core::ptr::write(core::ptr::addr_of_mut!(APP_TRACE), true); }
        }
    }

    fn trace_obj(&self, tag: &[u8], sender: u64, receiver: u64, at: u64, kind: u64, weak: u64, cookie: u64) {
        let mut out = [0u8; 160];
        let mut n = 0usize;
        for &b in tag {
            if n < out.len() { out[n] = b; n += 1; }
        }
        for value in [sender, receiver, at, kind, weak, cookie] {
            if n < out.len() { out[n] = b' '; n += 1; }
            let mut d = [0u8; 20];
            let mut k = 0usize;
            let mut v = value;
            if v == 0 { d[0] = b'0'; k = 1; } else { while v != 0 { d[k] = b'0' + (v % 10) as u8; k += 1; v /= 10; } }
            while k > 0 { k -= 1; if n < out.len() { out[n] = d[k]; n += 1; } }
        }
        if n < out.len() { out[n] = b'\r'; n += 1; }
        if n < out.len() { out[n] = b'\n'; n += 1; }
        syscall::klog(&out[..n]);
    }

    /// Rewrites `BINDER_TYPE_BINDER` objects in an outgoing parcel to broker
    /// handles and records their owner/weakref/BBinder triple so transactions
    /// sent back to those handles can be delivered to the owning process.
    fn translate_outgoing(
        &mut self,
        sender_tgid: u64,
        receiver_tgid: u64,
        buf: &mut [u8],
        len: usize,
        offsets: &[u8],
        refs: &mut [u8],
        refs_used: &mut usize,
    ) {
        let mut index = 0usize;
        while index + 8 <= offsets.len() {
            let at = u64::from_le_bytes(offsets[index..index + 8].try_into().unwrap()) as usize;
            index += 8;
            if at + 24 > len {
                continue;
            }
            let kind = u32::from_le_bytes(buf[at..at + 4].try_into().unwrap());
            if kind == 0x7368_2a85_u32 {
                // A binder handle being sent back to the process that owns the
                // underlying node: the broker model uses one global handle
                // space, while libbinder expects a local `BINDER_TYPE_BINDER`
                // pointer for objects owned by the receiving process. Without
                // this, ServiceRecord tokens came back to system_server as
                // BinderProxy and AMS rejected them with "Invalid service
                // token".
                let handle = u32::from_le_bytes(buf[at + 8..at + 12].try_into().unwrap());
                if receiver_tgid != 0 {
                    if let Some(node) = self.nodes.iter().find(|node| {
                        node.used && node.owner == receiver_tgid && node.owner != 0 && node.handle == handle
                    }) {
                        buf[at..at + 4].copy_from_slice(&FLAT_TYPE_BINDER.to_le_bytes());
                        buf[at + 8..at + 16].copy_from_slice(&node.binder.to_le_bytes());
                        buf[at + 16..at + 24].copy_from_slice(&node.cookie.to_le_bytes());
                    }
                }
                continue;
            }
            if kind != FLAT_TYPE_BINDER {
                continue;
            }
            let weak = u64::from_le_bytes(buf[at + 8..at + 16].try_into().unwrap());
            let cookie = u64::from_le_bytes(buf[at + 16..at + 24].try_into().unwrap());
            if weak == 0 {
                continue;
            }
            let existing = self.nodes.iter().find(|node| {
                node.used && node.owner == sender_tgid && node.binder == weak && node.cookie == cookie
            }).map(|node| node.handle);
            let mut created = false;
            let handle = if let Some(handle) = existing {
                handle
            } else if let Some(slot) = self.nodes.iter_mut().find(|node| !node.used) {
                let handle = self.next_handle;
                self.next_handle = self.next_handle.wrapping_add(1).max(FIRST_LOCAL_HANDLE);
                slot.used = true;
                slot.len = 0;
                slot.owner = sender_tgid;
                slot.binder = weak;
                slot.cookie = cookie;
                slot.handle = handle;
                slot.dead = false;
                created = true;
                handle
            } else {
                self.trace_obj(b"NODEFULL", sender_tgid, receiver_tgid, at as u64, 0, weak, cookie);
                continue;
            };
            if created {
                let at0 = *refs_used;
                if at0 + 40 <= refs.len() {
                    refs[at0..at0 + 4].copy_from_slice(&BR_INCREFS.to_le_bytes());
                    refs[at0 + 4..at0 + 12].copy_from_slice(&weak.to_le_bytes());
                    refs[at0 + 12..at0 + 20].copy_from_slice(&cookie.to_le_bytes());
                    refs[at0 + 20..at0 + 24].copy_from_slice(&BR_ACQUIRE.to_le_bytes());
                    refs[at0 + 24..at0 + 32].copy_from_slice(&weak.to_le_bytes());
                    refs[at0 + 32..at0 + 40].copy_from_slice(&cookie.to_le_bytes());
                    *refs_used = at0 + 40;
                } else {
                    self.trace_obj(b"REFFULL", sender_tgid, receiver_tgid, at as u64, 0, weak, cookie);
                }
            }
            buf[at..at + 4].copy_from_slice(&0x7368_2a85_u32.to_le_bytes()); // BINDER_TYPE_HANDLE
            buf[at + 8..at + 16].copy_from_slice(&u64::from(handle).to_le_bytes());
            buf[at + 16..at + 24].copy_from_slice(&0_u64.to_le_bytes());
        }
    }

    fn serve_local(
        &mut self,
        seq: u64,
        sender: u64,
        data: &TransactionData,
        payload: &[u8],
        offsets: &[u8],
    ) -> bool {
        let code = data.code;
        if (sender >> 32) == 202 || (sender >> 32) == 11 { dbg3(b"LOC", sender >> 32, code as u64, 0); }
        // The synthetic `apexservice` proxy is handle 0 (see
        // register_synthetic): transactions carry the IApexService
        // descriptor, which distinguishes them from servicemanager calls.
        // Every boot-time method is answered with an empty array / null.
        // A service *lookup* carries the servicemanager descriptor followed by
        // the requested name; the name can itself look like another
        // interface's descriptor (e.g. the suspend HAL's instance name). Only
        // transactions addressed to a synthetic HAL carry that interface's
        // own token instead of the servicemanager token.
        let is_service_manager_call =
            payload_has_utf16(payload, b"android.os.IServiceManager");
        if !is_service_manager_call && payload_has_utf16(payload, b"android.apex.IApexService") {
            let mut reply = [0_u8; 8];
            reply[0..4].copy_from_slice(&0_i32.to_le_bytes());
            reply[4..8].copy_from_slice(&0_i32.to_le_bytes());
            return reply_pair(seq, code, &reply);
        }
        // Methods without an argument do not carry a parseable interface-token
        // payload here; answer them before the name parser runs.
        if code == IS_DECLARED {
            // `boolean isDeclared(String)`: status word plus whether the name
            // is in our node table. `ServiceManager.waitForDeclaredService()`
            // is literally `isDeclared(name) ? waitForService(name) : null`,
            // so answering false here silently hid every synthetic HAL
            // (BatteryService fell back to HIDL and threw).
            let declared = parse_local(payload, false)
                .map(|(name, _)| {
                    let units = name.units();
                    self.nodes.iter().any(|node| {
                        node.used
                            && !node.dead
                            && node.len == units.len()
                            && node.units[..node.len] == *units
                    })
                })
                .unwrap_or(false);
            let mut payload = [0_u8; 8];
            payload[4..8].copy_from_slice(&(declared as i32).to_le_bytes());
            return reply_pair(seq, code, &payload);
        }
        if matches!(
            code,
            LIST_SERVICES_CALL | GET_SERVICE_DEBUG_INFO | GET_DECLARED_INSTANCES | GET_UPDATABLE_NAMES
        ) {
            // Empty typed array: status followed by a zero element count.
            let mut payload = [0_u8; 8];
            payload[4..8].copy_from_slice(&0_i32.to_le_bytes());
            return reply_pair(seq, code, &payload);
        }
        if code == UPDATABLE_VIA_APEX {
            // Nullable String: a -1 length reads back as null.
            let mut body = ReplyBuf::new();
            body.i32(-1);
            return reply_return(seq, code, &body);
        }
        if code == GET_CONNECTION_INFO {
            // Nullable parcelable: a zero presence flag reads back as null.
            let mut body = ReplyBuf::new();
            body.i32(0);
            return reply_return(seq, code, &body);
        }
        if matches!(
            code,
            REGISTER_FOR_NOTIFICATIONS
                | UNREGISTER_FOR_NOTIFICATIONS
                | REGISTER_CLIENT_CALLBACK
                | TRY_UNREGISTER_SERVICE
        ) {
            // Notification and lazy-service lifetime callbacks are not
            // modelled yet; all of these AIDL methods are void, so a
            // NO_EXCEPTION status is a well-formed reply. In particular
            // AidlLazyServiceRegistrar aborts the whole service (artd) when
            // registerClientCallback comes back FAILED_TRANSACTION.
            let status = 0_i32.to_le_bytes();
            return reply_pair(seq, code, &status);
        }
        // An addService parcel carries the binder object in the offsets
        // table, so the name and object can be decoded exactly instead of
        // guessing a start offset (the old heuristic read the object out of
        // the middle of the name and left the client waiting for a reply).
        let parsed = if code == ADD_SERVICE && offsets.len() >= 8 {
            parse_add_service(payload, offsets)
        } else {
            parse_local(payload, code == ADD_SERVICE)
        };
        let Some((name, object)) = parsed else {
            klog_dec(b"ADDFAIL c=", code as u64);
            return false;
        };
        if code == ADD_SERVICE {
            let Some((kind, binder, cookie)) = object else {
                return false;
            };
            if kind != FLAT_TYPE_BINDER || binder == 0 {
                return false;
            }
            let Some(slot) = self.nodes.iter_mut().find(|node| !node.used) else {
                self.trace_obj(b"ADDFULL", sender >> 32, 0, self.next_handle as u64, 0, binder, cookie);
                return false;
            };
            let units = name.units();
            let len = units.len().min(LOCAL_NAME_UNITS);
            slot.used = true;
            slot.units[..len].copy_from_slice(&units[..len]);
            slot.len = len;
            slot.handle = self.next_handle;
            slot.owner = sender >> 32;
            slot.binder = binder;
            slot.cookie = cookie;
            slot.dead = false;
            dbg3(b"ADD", slot.handle as u64, slot.owner, slot.binder);
            dbg3(b"ADC", slot.cookie, len as u64, slot.units[0] as u64);
            klog_dec(b"ADD h=", slot.handle as u64);
            {
                let mut b = [0u8; 64];
                let mut at = 0usize;
                for i in 0..slot.len.min(32) {
                    let unit = slot.units[i];
                    b[at] = if unit < 128 { unit as u8 } else { b'?' };
                    at += 1;
                }
                b[at] = b'\r'; b[at + 1] = b'\n'; at += 2;
                trace_log(&b[..at]);
            }
            self.next_handle = self.next_handle.wrapping_add(1).max(FIRST_LOCAL_HANDLE);
            let status = 0_i32.to_le_bytes();
            return reply_pair_with_refs(seq, code, &status, binder, cookie);
        }
        if matches!(
            code,
            GET_SERVICE | CHECK_SERVICE | GET_SERVICE2 | CHECK_SERVICE2
        ) {
            {
                let mut b = [0u8; 80];
                let mut at = 0usize;
                b[at] = b'S'; at += 1;
                let mut v = code as u64;
                let mut d = [0u8; 10];
                let mut n = 0;
                if v == 0 { d[0] = b'0'; n = 1; } else { while v != 0 { d[n] = b'0' + (v % 10) as u8; n += 1; v /= 10; } }
                while n > 0 { n -= 1; b[at] = d[n]; at += 1; }
                b[at] = b':'; at += 1;
                let u = name.units();
                let n = u.len().min(24);
                for i in 0..n { b[at] = if u[i] < 128 { u[i] as u8 } else { b'?' }; at += 1; }
                b[at] = b'\r'; b[at+1] = b'\n'; at += 2;
                trace_log(&b[..at]);
            }
            let units = name.units();
            let handle = self
                .nodes
                .iter()
                .find(|node| {
                    node.used
                        && !node.dead
                        && node.len == units.len()
                        && node.units[..node.len] == *units
                })
                .map(|node| node.handle);
            if handle.is_none() {
                // Low-volume diagnostic: only names the broker cannot resolve
                // (those drive waitForService retry loops).
                let mut line = [0_u8; 72];
                let mut at = 0usize;
                for &byte in b"MISS s=" { line[at] = byte; at += 1; }
                let mut digits = [0u8; 10];
                let mut n = 0usize;
                let mut v = sender >> 32;
                if v == 0 { digits[0] = b'0'; n = 1; } else { while v != 0 { digits[n] = b'0' + (v % 10) as u8; n += 1; v /= 10; } }
                while n > 0 { n -= 1; line[at] = digits[n]; at += 1; }
                line[at] = b' '; at += 1;
                let count = units.len().min(40);
                for i in 0..count {
                    let unit = units[i];
                    line[at] = if unit >= 0x20 && unit <= 0x7e { unit as u8 } else { b'?' };
                    at += 1;
                }
                line[at] = b'\r'; line[at + 1] = b'\n'; at += 2;
                syscall::klog(&line[..at]);
            }
            return reply_service(seq, code, handle);
        }
        false
    }

    fn on_transaction(
        &mut self,
        seq: u64,
        sender: u64,
        data: &TransactionData,
        payload: &[u8],
        offsets: &[u8],
    ) -> bool {
        let Some(node) = self
            .nodes
            .iter()
            .find(|node| node.used && !node.dead && node.handle == data.target as u32)
            .copied()
        else {
            return false;
        };
        let owner = node.owner;
        let sender_tgid = sender >> 32;
        self.start_app_trace(sender_tgid);
        if self.app_trace() {
            self.trace_obj(
                b"TRX",
                sender_tgid,
                owner,
                data.code as u64,
                payload.len().min(QCAP) as u64,
                offsets.len().min(QCAP) as u64,
                data.flags as u64,
            );
        }
        if owner == 0 {
            let mut descriptor = [0_u8; DESCRIPTOR_UNITS];
            let dlen = node.descriptor_len;
            descriptor[..dlen].copy_from_slice(&node.descriptor[..dlen]);
            let descriptor = &descriptor[..dlen];
            if data.code == INTERFACE_TRANSACTION {
                return reply_descriptor(seq, data.code, descriptor);
            }
            if descriptor == b"android.system.suspend.ISystemSuspend" {
                if data.code == 1 {
                    // acquireWakeLock(WakeLockType, String) -> IWakeLock. The
                    // JNI only uses the lock to keep the CPU up across
                    // autosuspend and tolerates a null blocker (it checks
                    // before every release), so answer with a well-formed null
                    // binder instead of inventing a second remote object.
                    return reply_service(seq, GET_SERVICE, None);
                }
                let ok = 0_i32.to_le_bytes();
                return reply_pair(seq, data.code, &ok);
            }
            if descriptor == b"android.system.suspend.internal.ISuspendControlServiceInternal" {
                // PowerManagerService waits for `suspend_control_internal`;
                // without a node system_server spams the wait loop. The
                // autosuspend control surface is not needed in QEMU, so all
                // methods answer with a zero status/boolean.
                let ok = 0_i32.to_le_bytes();
                return reply_pair(seq, data.code, &ok);
            }
            if descriptor == b"android.system.suspend.IWakeLock" {
                // release() is one-way; no reply is expected.
                return true;
            }
            if descriptor == b"android.hardware.graphics.allocator.IAllocator" {
                // Synthetic gralloc allocator for the mapper library the image
                // ships as mapper.silver.so. Buffers are metadata-only handles
                // with no FDs: the UI stack never scans out a real device.
                match data.code {
                    0x00ff_ffff => {
                        // getInterfaceVersion -> status + int32 version (IAllocator V2)
                        let mut body = ReplyBuf::new();
                        body.i32(2);
                        return reply_return(seq, data.code, &body);
                    }
                    0x00ff_fffe => {
                        // getInterfaceHash
                        let mut body = ReplyBuf::new();
                        body.string("");
                        return reply_return(seq, data.code, &body);
                    }
                    3 => {
                        // isSupported(BufferDescriptorInfo) -> bool
                        let mut body = ReplyBuf::new();
                        body.boolean(true);
                        return reply_return(seq, data.code, &body);
                    }
                    4 => {
                        // getIMapperLibrarySuffix() -> String
                        let mut body = ReplyBuf::new();
                        body.string("silver");
                        return reply_return(seq, data.code, &body);
                    }
                    2 => {
                        let (width, height, layer, format, usage) =
                            parse_allocate2(payload).unwrap_or((1, 1, 1, 1, 0));
                        let stride = width;
                        let size = (width as u64)
                            .saturating_mul(height as u64)
                            .saturating_mul(layer as u64)
                            .saturating_mul(4);
                        let id = self.next_buffer_id;
                        self.next_buffer_id = self.next_buffer_id.wrapping_add(1).max(1);
                        return reply_alloc_result(
                            seq,
                            data.code,
                            stride,
                            width,
                            height,
                            layer,
                            format,
                            usage,
                            size,
                            id,
                        );
                    }
                    _ => return reply_status_ok(seq, data.code),
                }
            }
            if descriptor == b"android.gui.ISurfaceComposer" {
                return self.serve_surface_composer(seq, data.code, data.target as u32);
            }
            if descriptor == b"android.gui.ISurfaceComposerClient" {
                if data.code == 1 {
                    // createSurface(CreateSurfaceArgs) -> CreateSurfaceResult
                    // { IBinder handle; int layerId; String layerName;
                    //   int transformHint; }
                    return reply_create_surface(seq, data.code, self.surface_layer);
                }
                return reply_status_ok(seq, data.code);
            }
            if descriptor.is_empty() {
                // Opaque tokens (surface layers, window infos publishers).
                return reply_status_ok(seq, data.code);
            }
            if descriptor == b"android.service.gatekeeper.IGateKeeperService" {
                // No gatekeeperd. BiometricService insists on a non-null
                // binder at construction. getSecureUserId (4) answers 0; the
                // enrollment/verification calls are void no-ops.
                if data.code == 4 {
                    let mut body = ReplyBuf::new();
                    body.i64(0);
                    return reply_return(seq, data.code, &body);
                }
                return reply_status_ok(seq, data.code);
            }
            if descriptor == b"android.media.IAudioService" {
                // The real AudioService is stubbed out (no audioserver/HAL).
                // Clients such as MediaSessionService still bind IAudioService
                // and dereference it (registerPlaybackCallback NPE'd on null).
                // Every call is answered as a void success; typed getters will
                // be filled in as callers need them.
                return reply_status_ok(seq, data.code);
            }
            if descriptor == b"android.os.IStatsManagerService" {
                // statsd is absent. StatsManager registers pull-atom
                // callbacks from several phase-500 handlers (UriGrants,
                // BatteryStats); all of those calls return void. Unknown
                // codes would otherwise fall through to serve_synthetic,
                // which only answers two IPC constants and lets the kernel
                // turn the rest into BR_DEAD_REPLY (DeadObjectException).
                return reply_status_ok(seq, data.code);
            }
            if descriptor == b"android.os.IStatsd" {
                // statsd is a native daemon this image does not start.
                // StatsCompanionService fetches it with waitForService("stats")
                // during StartStatsCompanion, and native clients wait on the
                // same name; without a node, the wait makes SystemUI's main
                // thread ANR. Publish a broker-owned IStatsd: void calls such
                // as statsCompanionReady/bootCompleted succeed, array getters
                // return empty arrays instead of null/dead replies.
                match data.code {
                    11 | 12 | 16 | 26 | 29 => {
                        // byte[] getData/getMetadata, long[] experiment ids
                        // and config/restricted-metrics change sets: AIDL
                        // array encoding is an int32 element count after OK.
                        let mut payload = [0_u8; 8];
                        payload[4..8].copy_from_slice(&0_i32.to_le_bytes());
                        return reply_pair(seq, data.code, &payload);
                    }
                    _ => return reply_status_ok(seq, data.code),
                }
            }
            if descriptor == b"android.net.IDnsResolver" {
                // No netd/dnsresolver daemon. ConnectivityService calls
                // isAlive() in its constructor and NPEs on a null binder.
                match data.code {
                    1 => {
                        let mut body = ReplyBuf::new();
                        body.boolean(true);
                        return reply_return(seq, data.code, &body);
                    }
                    7 => {
                        let mut body = ReplyBuf::new();
                        body.string("");
                        return reply_return(seq, data.code, &body);
                    }
                    _ => return reply_status_ok(seq, data.code),
                }
            }
            if descriptor == b"android.os.IStoraged" {
                // storaged is absent; its only queries are uid I/O stats.
                if data.code == 3 {
                    let mut body = ReplyBuf::new();
                    body.i32(0);
                    return reply_return(seq, data.code, &body);
                }
                return reply_status_ok(seq, data.code);
            }
            if descriptor == b"android.os.IVold" {
                // vold is a native daemon that this image does not start.
                // StorageManagerService dereferences IVold unconditionally
                // (`needsCheckpoint()` right after fstrim), so publish a
                // node whose mutating calls are no-ops and whose queries say
                // "no checkpointing / no encryption, zero sizes".
                match data.code {
                    26 | 67 => {
                        let mut body = ReplyBuf::new();
                        body.string("");
                        return reply_return(seq, data.code, &body);
                    }
                    35 | 69 => {
                        // Null FileDescriptor.
                        let mut body = ReplyBuf::new();
                        body.i32(-1);
                        return reply_return(seq, data.code, &body);
                    }
                    71 => {
                        // Null IncrementalFileSystemControlParcel.
                        let mut body = ReplyBuf::new();
                        body.i32(0);
                        return reply_return(seq, data.code, &body);
                    }
                    45 => {
                        // int[] getUnlockedUsers(): empty typed array.
                        let mut body = ReplyBuf::new();
                        body.i32(0);
                        return reply_return(seq, data.code, &body);
                    }
                    53 | 54 | 55 | 62 | 63 | 64 | 70 | 80 | 81 => {
                        let mut body = ReplyBuf::new();
                        body.boolean(false);
                        return reply_return(seq, data.code, &body);
                    }
                    31 | 34 | 77 | 78 | 79 | 82 => {
                        let mut body = ReplyBuf::new();
                        body.i32(0);
                        return reply_return(seq, data.code, &body);
                    }
                    76 => {
                        let mut body = ReplyBuf::new();
                        body.i64(0);
                        return reply_return(seq, data.code, &body);
                    }
                    _ => return reply_status_ok(seq, data.code),
                }
            }
            if descriptor == b"android.os.IIdmap2" {
                // `idmap2d` is not present; OverlayManager's IdmapManager
                // otherwise loops in waitForService("idmap").
                match data.code {
                    1 => {
                        let mut reply = [0_u8; 8];
                        reply[4..8].copy_from_slice(&0_i32.to_le_bytes());
                        return reply_pair(seq, data.code, &reply);
                    }
                    3 | 4 => {
                        let mut body = ReplyBuf::new();
                        body.boolean(false);
                        return reply_return(seq, data.code, &body);
                    }
                    5 => {
                        let mut reply = [0_u8; 8];
                        reply[4..8].copy_from_slice(&0_i32.to_le_bytes());
                        return reply_pair(seq, data.code, &reply);
                    }
                    _ => return reply_status_ok(seq, data.code),
                }
            }
            if descriptor == b"android.os.incremental.IIncrementalService" {
                // The native `incremental` (incfs) daemon does not exist in
                // this guest. Publishing a broker-owned node unblocks the
                // `waitForService("incremental")` loop; every operation then
                // fails cleanly instead of hanging the caller.
                match data.code {
                    1 | 2 | 3 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 => {
                        let mut body = ReplyBuf::new();
                        body.i32(-1);
                        return reply_return(seq, data.code, &body);
                    }
                    4 | 21 | 22 | 23 | 24 => {
                        let mut body = ReplyBuf::new();
                        body.boolean(false);
                        return reply_return(seq, data.code, &body);
                    }
                    16 => {
                        let mut body = ReplyBuf::new();
                        body.f32(0.0);
                        return reply_return(seq, data.code, &body);
                    }
                    17 | 18 => {
                        let mut reply = [0_u8; 8];
                        reply[4..8].copy_from_slice(&0_i32.to_le_bytes());
                        return reply_pair(seq, data.code, &reply);
                    }
                    _ => return reply_status_ok(seq, data.code),
                }
            }
            if descriptor == b"android.net.INetd" {
                // NetworkManagementService (and ConnectivityService) block in
                // ServiceManager.waitForService("network_management") without
                // netd. Publish a broker-owned node; the calls made during
                // early boot are void/enablement knobs, so answer OK.
                return reply_status_ok(seq, data.code);
            }
            if descriptor == b"android.net.ITetheringConnector" {
                // Every method is oneway/void. Methods that take an
                // IIntResultListener (tether/untether/setUsbTethering/
                // start/stop/isTetheringSupported/stopAll/setPrefer) must
                // invoke onResult or synchronous legacy callers like
                // SystemUI's isTetheringSupported() throw "Callback timeout".
                if matches!(data.code, 1 | 2 | 3 | 4 | 5 | 6 | 9 | 10 | 12) {
                    if let (Some((binder, cookie)), Some(token)) =
                        (first_binder(payload, offsets), Name::from_ascii(b"android.net.IIntResultListener"))
                    {
                        let mut cb = [0_u8; 96];
                        let cb_len = {
                            let mut writer = ParcelWriter::new(&mut cb);
                            if writer.write_i32(0).is_some()
                                && writer.write_i32(-1).is_some()
                                && writer.write_i32(0x5359_5354).is_some()
                                && writer.write_string16(&token).is_some()
                                && writer.write_i32(0).is_some()
                            {
                                writer.len()
                            } else {
                                0
                            }
                        };
                        let mut cb_tx = [0_u8; 256];
                        let mut out = [0_u8; 512];
                        if cb_len > 0 {
                            if let Some(txlen) =
                                build_oneway(1, binder, cookie, &cb[..cb_len], &mut cb_tx)
                            {
                                // Acquire the caller's JavaBBinder strongly before the
                                // callback transaction runs, then deliver the callback
                                // inline ahead of the oneway completion so libbinder
                                // executes refs -> transaction -> complete in order.
                                let mut at = 0usize;
                                out[at..at + 4].copy_from_slice(&BR_INCREFS.to_le_bytes());
                                out[at + 4..at + 12].copy_from_slice(&binder.to_le_bytes());
                                out[at + 12..at + 20].copy_from_slice(&cookie.to_le_bytes());
                                at += 20;
                                out[at..at + 4].copy_from_slice(&BR_ACQUIRE.to_le_bytes());
                                out[at + 4..at + 12].copy_from_slice(&binder.to_le_bytes());
                                out[at + 12..at + 20].copy_from_slice(&cookie.to_le_bytes());
                                at += 20;
                                out[at..at + txlen].copy_from_slice(&cb_tx[..txlen]);
                                at += txlen;
                                out[at..at + 4]
                                    .copy_from_slice(&BR_TRANSACTION_COMPLETE.to_le_bytes());
                                at += 4;
                                if data.flags & TF_ONE_WAY == 0 {
                                    let mut writer = ReadWriter::new(&mut out[at..]);
                                    let reply = TransactionData {
                                        code: data.code,
                                        ..Default::default()
                                    };
                                    if writer
                                        .transaction(
                                            BR_REPLY,
                                            reply,
                                            &0_i32.to_le_bytes(),
                                            &[],
                                        )
                                        .is_ok()
                                    {
                                        at += writer.len();
                                    }
                                }
                                return syscall::port_reply(seq, &out[..at]);
                            }
                        }
                    }
                }
                return reply_status_ok(seq, data.code);
            }
            if descriptor == b"android.hardware.ICameraService" {
                // addListener (5) returns CameraStatus[]; getNumberOfCameras
                // (1) returns int. No cameras exist on this machine.
                if data.code == 1 || data.code == 5 {
                    let mut body = ReplyBuf::new();
                    body.i32(0);
                    return reply_return(seq, data.code, &body);
                }
                return reply_status_ok(seq, data.code);
            }
            if descriptor == b"android.media.IMediaPlayerService" {
                return reply_status_ok(seq, data.code);
            }
            if descriptor == b"android.media.IAudioPolicyService"
                || descriptor == b"android.media.IAudioFlingerService"
            {
                return reply_status_ok(seq, data.code);
            }
            if descriptor == b"android.hardware.health.IHealth" {
                return self.serve_health(seq, sender, data.code, payload, offsets);
            }
            if descriptor == b"android.gui.IDisplayEventConnection" {
                if data.code == 1 {
                    return self.serve_steal_channel(seq, data.code, sender >> 32);
                }
                if data.code == 2 {
                    // setVsyncRate(count): acknowledge; frame scheduling uses
                    // one-shot requestNextVsync().
                    return reply_status_ok(seq, data.code);
                }
                if data.code == 3 {
                    // requestNextVsync() is oneway: synthesize one VSync frame
                    // into this process's BitTube, then acknowledge without a
                    // BR_REPLY (libbinder only waits for completion).
                    return self.serve_request_vsync(seq, sender >> 32);
                }
                if data.code == 4 {
                    return self.serve_latest_vsync(seq, data.code);
                }
                if data.code == 5 {
                    // getSchedulingPolicy(): int32 enum in the reply body.
                    let mut body = ReplyBuf::new();
                    body.i32(0);
                    return reply_return(seq, data.code, &body);
                }
                return reply_status_ok(seq, data.code);
            }
            return Self::serve_synthetic(seq, data.code);
        }
        let sender_tid = sender & 0xffff_ffff;
        if sender_tgid == 11 || sender_tgid == 202 || owner == 11 || owner == 202 {
            dbg3(b"TX", sender_tgid, data.target as u64, data.code as u64);
            if owner != sender_tgid { dbg3(b"TON", owner, node.binder, node.cookie); }
        }
        // Convert binder objects passed by the sender into broker handles so
        // the receiver can call back (IApplicationThread in attachApplication).
        let payload_len = payload.len().min(QCAP);
        let offsets_len = offsets.len().min(QCAP);
        klog_dec(b"FWD c=", data.code as u64);
        klog_dec(b" h=", data.target);
        klog_dec(b" o=", owner);
        let mut refs_used = 0usize;
        let built = unsafe {
            let payload_scratch = scratch_payload();
            payload_scratch[..payload_len].copy_from_slice(&payload[..payload_len]);
            let offsets_scratch = scratch_offsets();
            offsets_scratch[..offsets_len].copy_from_slice(&offsets[..offsets_len]);
            let refs = scratch_refs();
            self.translate_outgoing(
                sender_tgid,
                owner,
                &mut payload_scratch[..QCAP],
                payload_len,
                &offsets_scratch[..offsets_len],
                refs,
                &mut refs_used,
            );
            let out_scratch = scratch_out();
            build_transaction(
                data,
                &payload_scratch[..payload_len],
                &offsets_scratch[..offsets_len],
                node.binder,
                node.cookie,
                &mut out_scratch[..],
            )
        };
        let Some(len) = built else {
            return false;
        };
        if !send_ack_with_refs(seq, BR_TRANSACTION_COMPLETE, refs_used) {
            return false;
        }
        let mut await_slot = 0xffu8;
        if data.flags & TF_ONE_WAY == 0 {
            if let Some(index) = self.awaits.iter().position(|slot| !slot.used) {
                let slot = &mut self.awaits[index];
                slot.used = true;
                slot.client = sender_tid;
                slot.owner = owner;
                slot.server_tid = 0;
                slot.handle = data.target as u32;
                await_slot = index as u8;
                klog_dec(b"AW o=", owner);
                klog_dec(b" c=", data.code as u64);
            } else {
                klog_dec(b"NQA o=", owner);
            }
        }
        let delivered = unsafe {
            let out_scratch = scratch_out();
            self.deliver_tx(owner, &out_scratch[..len], await_slot)
        };
        delivered
    }

    /// `IDisplayEventConnection::getLatestVsyncEventData()`: returns one
    /// `ParcelableVsyncEventData` (non-null presence flag 1, then the
    /// hand-written `VsyncEventData::writeToParcel` fields; unlike generated
    /// structured parcelables there is no size word) so Choreographer
    /// frame-timeline queries succeed.
    fn serve_latest_vsync(&mut self, seq: u64, code: u32) -> bool {
        const FRAME_NS: i64 = 16_666_667;
        let timestamp = syscall::uptime_ticks().saturating_mul(10_000_000) as i64;
        let vsync_id = self.vsync_count.wrapping_add(1) as i64;
        let mut body = ReplyBuf::new();
        body.i32(1); // kNonNullParcelableFlag
        body.i64(FRAME_NS);
        body.i32(0); // preferredFrameTimelineIndex
        body.i32(1); // frameTimelinesLength
        body.i64(vsync_id);
        body.i64(timestamp.saturating_add(8_000_000));
        body.i64(timestamp.saturating_add(FRAME_NS));
        reply_return(seq, code, &body)
    }

    /// `IDisplayEventConnection::requestNextVsync()`:
    /// writes one 224-byte `DisplayEventReceiver::Event` (VSync) to the
    /// synthetic BitTube owned by the requesting process.
    fn serve_request_vsync(&mut self, seq: u64, owner_tgid: u64) -> bool {
        const FRAME_NS: u64 = 16_666_667;
        self.vsync_count = self.vsync_count.wrapping_add(1).max(1);
        let timestamp = syscall::uptime_ticks()
            .saturating_mul(10_000_000)
            .saturating_add(self.vsync_count);
        let vsync_id = self.vsync_count;
        let mut event = [0_u8; 224];
        // DisplayEventReceiver::DISPLAY_EVENT_VSYNC = fourcc('v','s','y','n')
        event[0..4].copy_from_slice(&0x7673_796e_u32.to_le_bytes());
        event[8..16].copy_from_slice(&1_u64.to_le_bytes()); // displayId
        event[16..24].copy_from_slice(&timestamp.to_le_bytes());
        event[24..28].copy_from_slice(&1_u32.to_le_bytes()); // VSync.count
        // VsyncEventData begins at offset 32 (union aligns it to 8 bytes).
        event[32..40].copy_from_slice(&FRAME_NS.to_le_bytes());
        event[40..44].copy_from_slice(&0_u32.to_le_bytes()); // preferred timeline
        event[44..48].copy_from_slice(&1_u32.to_le_bytes()); // timelines length
        event[48..52].copy_from_slice(&0_u32.to_le_bytes()); // queued buffers
        event[56..64].copy_from_slice(&vsync_id.to_le_bytes());
        event[64..72].copy_from_slice(&timestamp.saturating_add(8_000_000).to_le_bytes());
        event[72..80].copy_from_slice(&timestamp.saturating_add(FRAME_NS).to_le_bytes());
        for index in 0..self.bit_count {
            if self.bit_owners[index] == owner_tgid {
                let _ = syscall::fd_send(self.bit_peers[index].0, &event);
            }
        }
        reply_complete(seq)
    }

    /// `IDisplayEventConnection::stealReceiveChannel`: hands the client a
    /// BitTube as two `BINDER_TYPE_FD` objects (receive end, send end). The
    /// kernel translates them into the caller's descriptor table, which is
    /// what the binder driver does for a real SF.
    fn serve_steal_channel(&mut self, seq: u64, code: u32, owner_tgid: u64) -> bool {
        let (Some((receive, receive_peer)), Some((send_peer, send))) =
            (syscall::socketpair(), syscall::socketpair())
        else {
            return reply_status_ok(seq, code);
        };
        if self.bit_count < self.bit_peers.len() {
            self.bit_peers[self.bit_count] = (receive_peer, send_peer);
            self.bit_owners[self.bit_count] = owner_tgid;
            self.bit_count += 1;
        }
        let mut payload = [0_u8; 56];
        payload[0..4].copy_from_slice(&0_i32.to_le_bytes()); // OK status
        payload[4..8].copy_from_slice(&1_i32.to_le_bytes()); // parcelable present
        let mut put_fd = |at: usize, fd: u64| {
            payload[at..at + 4].copy_from_slice(&0x6664_2a85_u32.to_le_bytes());
            payload[at + 4..at + 8].copy_from_slice(&0_u32.to_le_bytes());
            payload[at + 8..at + 16].copy_from_slice(&fd.to_le_bytes());
            payload[at + 16..at + 24].copy_from_slice(&1_u64.to_le_bytes());
        };
        put_fd(8, receive);
        put_fd(32, send);

        let mut offsets = [0_u8; 16];
        offsets[0..8].copy_from_slice(&8_u64.to_le_bytes());
        offsets[8..16].copy_from_slice(&32_u64.to_le_bytes());
        let mut out = [0_u8; android_proto::MAX_PAYLOAD];
        let len = {
            let mut writer = ReadWriter::new(&mut out);
            if writer.status(BR_TRANSACTION_COMPLETE).is_err() {
                return false;
            }
            let data = TransactionData {
                code,
                ..Default::default()
            };
            if writer
                .transaction(BR_REPLY, data, &payload, &offsets)
                .is_err()
            {
                return false;
            }
            writer.len()
        };
        syscall::port_reply(seq, &out[..len])
    }

    /// Answers the `ISurfaceComposer` calls DisplayManagerService makes before
    /// the boot phase that needs a default display. The replies use the AIDL
    /// C++ parcelable encoding (each parcelable is a size word plus fields,
    /// each nested parcelable a presence word first).
    fn serve_surface_composer(&self, seq: u64, code: u32, handle: u32) -> bool {
        if code == 3 {
            // `ISurfaceComposer::createConnection()`: bootFinished(1),
            // createDisplayEventConnection(2), createConnection(3).
            // SurfaceComposerClient's onFirstRef treats a non-binder reply as
            // BAD_TYPE, which then makes the window-infos listener
            // registration fail and system_server unusable.
            return reply_service(seq, GET_SERVICE, Some(self.surface_client));
        }
        if code == SC_GET_PHYSICAL_DISPLAY_TOKEN {
            // `@nullable IBinder`: a plain strong-binder object, token handle.
            return reply_service(seq, GET_SERVICE, Some(handle));
        }
        if code == SC_CREATE_DISPLAY_EVENT_CONNECTION {
            // The receiver immediately calls stealReceiveChannel() on this
            // object to obtain its BitTube.
            return reply_service(seq, GET_SERVICE, Some(self.event_connection));
        }
        let mut out = ReplyBuf::new();
        match code {
            SC_GET_PHYSICAL_DISPLAY_IDS => {
                out.i32(1);
                out.i64(SC_DISPLAY_ID);
            }
            SC_GET_STATIC_DISPLAY_INFO => {
                out.parcelable(|w| {
                    w.i32(0); // DisplayConnectionType.Internal
                    w.i32(-1); // port
                    w.f32(1.0); // density (densityDpi / 160)
                    w.boolean(false); // secure
                    w.i32(0); // deviceProductInfo: null
                    w.i32(0); // installOrientation
                    w.i32(0); // extra rotation field
                });
            }
            SC_GET_DYNAMIC_DISPLAY_INFO_FROM_ID => {
                out.parcelable(|w| {
                    w.i32(1); // one supported mode
                    w.parcelable(display_mode);
                    w.i32(1); // activeDisplayModeId
                    w.f32(60.0); // renderFrameRate
                    w.i32(1);
                    w.i32(0); // supportedColorModes = [NATIVE]
                    w.i32(0); // activeColorMode
                    w.parcelable(|h| {
                        h.i32(0); // supportedHdrTypes
                        h.f32(0.0);
                        h.f32(0.0);
                        h.f32(0.0);
                    });
                    w.boolean(false); // autoLowLatencyModeSupported
                    w.boolean(false); // gameContentTypeSupported
                    w.i32(-1); // preferredBootDisplayMode
                    w.boolean(false); // hasArrSupport
                    w.parcelable(|f| {
                        f.f32(60.0);
                        f.f32(60.0);
                    });
                    w.i32(1);
                    w.f32(60.0); // supportedRefreshRates
                });
            }
            SC_GET_DESIRED_DISPLAY_MODE_SPECS => {
                out.parcelable(|w| {
                    w.i32(1); // defaultMode
                    w.boolean(false); // allowGroupSwitching
                    w.parcelable(refresh_ranges);
                    w.parcelable(refresh_ranges);
                    w.i32(0); // idleScreenRefreshRateConfig: null
                });
            }
            SC_GET_COMPOSITION_PREFERENCE => {
                out.parcelable(|w| {
                    // SRGB / RGBA_8888. Zero is Dataspace::UNKNOWN and maps to
                    // a null Java ColorSpace, which DisplayManagerService then
                    // dereferences through mWideColorSpace.
                    w.i32(1); // defaultDataspace
                    w.i32(1); // defaultPixelFormat
                    w.i32(1); // wideColorGamutDataspace
                    w.i32(1); // wideColorGamutPixelFormat
                });
            }
            SC_GET_OVERLAY_SUPPORT => {
                out.parcelable(|w| {
                    w.i32(0); // combinations
                    w.boolean(false); // supportMixedColorSpaces
                    w.i32(0); // lutProperties: null
                });
            }
            SC_GET_BOOT_DISPLAY_MODE_SUPPORT | SC_GET_HDR_OUTPUT_CONVERSION_SUPPORT => {
                out.boolean(false);
            }
            66 | 68 => {
                // `addWindowInfosListener(IWindowInfosListener)` returns a
                // parcelable { long listenerId; IWindowInfosPublisher }.
                // The GSI's AIDL places it at transaction 68 (66 in the
                // current upstream file); answer both.
                return reply_window_infos_listener(seq, code, self.window_infos_publisher);
            }
            _ => {
                // A void or informational call: OK status only.
                return reply_status_ok(seq, code);
            }
        }
        reply_return(seq, code, &out)
    }

    /// Answers the subset of `android.apex.IApexService` system_server calls
    /// during boot. `getActivePackages`/`getAllPackages` (7/8) return an empty
    /// `ApexInfo[]`: no APEX is updatable in this image, and an empty list lets
    /// CompatConfig fall back to the platform config files.
    /// Synthetic `android.hardware.health.IHealth/default`.
    ///
    /// BatteryService is the first core service and refuses to start when no
    /// health HAL registers. The real GSI ships the AIDL health HAL inside an
    /// APEX; the framework prefers AIDL over HIDL, so answering the AIDL
    /// interface removes the whole hwbinder/hwservicemanager dependency.
    ///
    /// `registerCallback` stores the caller's `BBinder*` and `update` pushes a
    /// one-way `healthInfoChanged` transaction back to that task with a
    /// hand-built `HealthInfo` parcel (AIDL parcelables are size-prefixed).
    fn serve_health(
        &mut self,
        seq: u64,
        sender: u64,
        code: u32,
        payload: &[u8],
        offsets: &[u8],
    ) -> bool {
        match code {
            1 => {
                if let Some((binder, cookie)) = first_binder(payload, offsets) {
                    self.health_cb_task = sender >> 32;
                    self.health_cb_binder = binder;
                    self.health_cb_cookie = cookie;
                    self.health_cb_valid = true;
                }
                reply_status_ok(seq, code)
            }
            2 => {
                self.health_cb_valid = false;
                reply_status_ok(seq, code)
            }
            3 => {
                // Reply before calling back: the client thread is blocked in
                // update() and the callback is asynchronous (oneway).
                let ok = reply_status_ok(seq, code);
                if self.health_cb_valid {
                    let mut body = ReplyBuf::new();
                    health_info(&mut body);
                    let mut out = [0_u8; 1024];
                    if let Some(len) = build_oneway(
                        1,
                        self.health_cb_binder,
                        self.health_cb_cookie,
                        &body.buf[..body.at],
                        &mut out,
                    ) {
                        self.deliver_tx(self.health_cb_task, &out[..len], 0xff);
                    }
                }
                ok
            }
            4 => {
                let mut body = ReplyBuf::new();
                body.i32(3_000_000); // charge counter uAh
                reply_return(seq, code, &body)
            }
            5 | 6 => {
                let mut body = ReplyBuf::new();
                body.i32(0);
                reply_return(seq, code, &body)
            }
            7 => {
                let mut body = ReplyBuf::new();
                body.i32(100);
                reply_return(seq, code, &body)
            }
            8 => {
                let mut body = ReplyBuf::new();
                body.i64(0);
                reply_return(seq, code, &body)
            }
            9 => {
                let mut body = ReplyBuf::new();
                body.i32(2); // BATTERY_STATUS_CHARGING
                reply_return(seq, code, &body)
            }
            10 | 11 | 16 => {
                // Empty typed arrays: status followed by a zero count.
                let mut reply = [0_u8; 8];
                reply[4..8].copy_from_slice(&0_i32.to_le_bytes());
                reply_pair(seq, code, &reply)
            }
            12 => {
                let mut body = ReplyBuf::new();
                health_info(&mut body);
                reply_return(seq, code, &body)
            }
            13 => reply_status_ok(seq, code),
            14 => {
                let mut body = ReplyBuf::new();
                body.i32(1); // DEFAULT charging policy
                reply_return(seq, code, &body)
            }
            15 => {
                let mut body = ReplyBuf::new();
                let start = body.begin();
                body.i64(0); // manufacturing date
                body.i64(0); // first usage
                body.i64(0); // state of health
                body.i32(-1); // serial number: null
                body.i32(0); // part status: unsupported
                body.end(start);
                reply_return(seq, code, &body)
            }
            _ => reply_status_ok(seq, code),
        }
    }

    fn serve_synthetic(seq: u64, code: u32) -> bool {
        trace_log(b"SYNTH\r\n");
        match code {
            7 | 8 => {
                let mut payload = [0_u8; 8];
                payload[0..4].copy_from_slice(&0_i32.to_le_bytes()); // NO_EXCEPTION
                payload[4..8].copy_from_slice(&0_i32.to_le_bytes()); // empty array
                reply_pair(seq, code, &payload)
            }
            _ => false,
        }
    }

    fn on_reply(
        &mut self,
        seq: u64,
        sender: u64,
        data: &TransactionData,
        payload: &[u8],
        offsets: &[u8],
    ) -> bool {
        let sender_tgid = sender >> 32;
        self.start_app_trace(sender_tgid);
        if self.app_trace() {
            self.trace_obj(
                b"RPL",
                sender_tgid,
                sender & 0xffff_ffff,
                data.code as u64,
                payload.len().min(QCAP) as u64,
                offsets.len().min(QCAP) as u64,
                data.flags as u64,
            );
        }
        if sender_tgid == 11 || sender_tgid == 202 { dbg3(b"RP", sender_tgid, data.code as u64, payload.len() as u64); }
        let payload_len = payload.len().min(QCAP);
        let offsets_len = offsets.len().min(QCAP);
        let mut refs_used = 0usize;
        unsafe {
            let payload_scratch = scratch_payload();
            payload_scratch[..payload_len].copy_from_slice(&payload[..payload_len]);
            let offsets_scratch = scratch_offsets();
            offsets_scratch[..offsets_len].copy_from_slice(&offsets[..offsets_len]);
            let refs = scratch_refs();
            self.translate_outgoing(
                sender_tgid,
                0,
                &mut payload_scratch[..QCAP],
                payload_len,
                &offsets_scratch[..offsets_len],
                refs,
                &mut refs_used,
            );
        }
        // Ack the service's BC_REPLY now; any binder objects it handed out have
        // their BR_INCREFS/BR_ACQUIRE notifications at the front of this same
        // reply, so libbinder takes strong references before sendReply returns.
        let acked = send_ack_with_refs(seq, BR_TRANSACTION_COMPLETE, refs_used);
        if !acked {
            return false;
        }
        // Match the exact owner binder thread first; fall back to a queued
        // await for the process, then to the first await owned by it.
        // Concurrent transactions from several threads of one process must not
        // receive each other's replies.
        let sender_tid = sender & 0xffff_ffff;
        let Some(index) = self
            .awaits
            .iter()
            .position(|slot| {
                slot.used && slot.owner == sender_tgid && slot.server_tid == sender_tid
            })
            .or_else(|| {
                self.awaits.iter().position(|slot| {
                    slot.used && slot.owner == sender_tgid && slot.server_tid == 0
                })
            })
            .or_else(|| {
                self.awaits
                    .iter()
                    .position(|slot| slot.used && slot.owner == sender_tgid)
            })
        else {
            klog_dec(b"NOREP o=", sender_tgid);
            if self.app_trace() {
                self.trace_obj(b"NREP", sender_tgid, 0, data.code as u64, payload_len as u64, offsets_len as u64, 0);
            }
            return acked;
        };
        let client = self.awaits[index].client;
        klog_dec(b"REP cli=", client);
        klog_dec(b" o=", sender_tgid);
        self.awaits[index].used = false;
        let built = unsafe {
            let payload_scratch = scratch_payload();
            let offsets_scratch = scratch_offsets();
            let out_scratch = scratch_out();
            build_reply(
                data,
                &payload_scratch[..payload_len],
                &offsets_scratch[..offsets_len],
                &mut out_scratch[..],
            )
        };
        let Some(len) = built else {
            klog_dec(b"BUILD p=", payload_len as u64);
            klog_dec(b" off=", offsets_len as u64);
            return acked;
        };
        let delivered = unsafe {
            let out_scratch = scratch_out();
            self.deliver_reply(client, &out_scratch[..len])
        };
        let _ = delivered;
        true
    }

    fn request_death_notification(&mut self, sender_tgid: u64, payload: &[u8]) {
        if payload.len() < 16 {
            return;
        }
        let handle = u32::from_le_bytes(payload[0..4].try_into().unwrap());
        let cookie = u64::from_le_bytes(payload[8..16].try_into().unwrap());
        let Some(owner) = self
            .nodes
            .iter()
            .find(|node| node.used && node.handle == handle && node.owner != 0)
            .map(|node| node.owner)
        else {
            return;
        };
        if owner == sender_tgid {
            return;
        }
        let slot = self.deaths.iter_mut().find(|slot| {
            slot.used
                && slot.recipient == sender_tgid
                && slot.handle == handle
                && slot.cookie == cookie
        });
        if let Some(slot) = slot {
            slot.owner = owner;
            return;
        }
        if let Some(slot) = self.deaths.iter_mut().find(|slot| !slot.used) {
            *slot = DeathSub {
                used: true,
                recipient: sender_tgid,
                owner,
                handle,
                cookie,
            };
        }
    }

    fn clear_death_notification(&mut self, sender_tgid: u64, payload: &[u8]) {
        if payload.len() < 16 {
            return;
        }
        let handle = u32::from_le_bytes(payload[0..4].try_into().unwrap());
        let cookie = u64::from_le_bytes(payload[8..16].try_into().unwrap());
        for slot in self.deaths.iter_mut() {
            if slot.used
                && slot.recipient == sender_tgid
                && slot.handle == handle
                && slot.cookie == cookie
            {
                slot.used = false;
            }
        }
    }

    /// Owner process exited: mark its live nodes dead and wake every process
    /// that linked a death recipient, mirroring `BR_DEAD_BINDER`.
    fn on_process_death(&mut self, dead_tgid: u64) {
        for slot in self.pending.iter_mut() {
            if slot.seq != 0 && slot.tgid == dead_tgid {
                *slot = EMPTY_PENDING;
            }
        }
        for edge in self.txq.iter_mut() {
            if edge.used && edge.task == dead_tgid {
                edge.used = false;
            }
        }
        for edge in self.repq.iter_mut() {
            if edge.used && edge.task == dead_tgid {
                edge.used = false;
            }
        }
        for node in self.nodes.iter_mut() {
            if node.used && node.owner == dead_tgid && node.owner != 0 {
                node.dead = true;
            }
        }
        for index in 0..self.deaths.len() {
            if !self.deaths[index].used || self.deaths[index].owner != dead_tgid {
                continue;
            }
            let recipient = self.deaths[index].recipient;
            let cookie = self.deaths[index].cookie;
            self.deaths[index].used = false;
            let mut command = [0_u8; 12];
            command[0..4].copy_from_slice(&BR_DEAD_BINDER.to_le_bytes());
            command[4..12].copy_from_slice(&cookie.to_le_bytes());
            self.deliver_tx(recipient, &command, 0xff);
        }
    }

    fn dispatch(&mut self, seq: u64, sender: u64, bytes: &[u8]) -> bool {
        let mut cursor = WriteCursor::new(bytes);
        // libbinder batches reference-count commands (BC_ACQUIRE/INCREFS/...)
        // with the transaction in one write buffer. Skip everything that is
        // not a transaction instead of rejecting the whole buffer, which made
        // every Java service lookup fail without a reply.
        let mut command = None;
        while let Some(next) = cursor.next().ok().flatten() {
            match next {
                Command::Transaction { .. } => {
                    command = Some(next);
                    break;
                }
                Command::Fixed { command: fixed, payload } => {
                    let sender_tgid = sender >> 32;
                    if fixed == BC_REQUEST_DEATH_NOTIFICATION {
                        self.request_death_notification(sender_tgid, payload);
                    } else if fixed == BC_CLEAR_DEATH_NOTIFICATION {
                        self.clear_death_notification(sender_tgid, payload);
                    }
                }
            }
        }
        let Some(command) = command else {
            klog_dec(b"NOCMD len=", bytes.len() as u64);
            let words = bytes.len() / 4;
            for index in 0..words.min(6) {
                let at = index * 4;
                let word = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
                klog_dec(b" w=", word as u64);
            }
            return false;
        };
        let Command::Transaction {
            command,
            data,
            payload,
            offsets,
        } = command
        else {
            return false;
        };
        if command == BC_TRANSACTION {
            trace_log(b"TX t=");
            klog_dec(b"", data.target);
            klog_dec(b" c=", data.code as u64);
            if data.target == 0 {
                return self.serve_local(seq, sender, &data, payload, offsets);
            }
            return self.on_transaction(seq, sender, &data, payload, offsets);
        }
        if command == BC_REPLY {
            return self.on_reply(seq, sender, &data, payload, offsets);
        }
        false
    }
}

fn queue_put(queue: &mut [Queued; QSLOTS], task: u64, bytes: &[u8], await_slot: u8) -> bool {
    let len = bytes.len().min(QCAP);
    let Some(slot) = queue.iter_mut().find(|slot| !slot.used || slot.task == task) else {
        return false;
    };
    slot.used = true;
    slot.task = task;
    slot.await_slot = await_slot;
    slot.len = len;
    slot.bytes[..len].copy_from_slice(&bytes[..len]);
    true
}

/// Decodes the name that ends exactly at `end`, where a `String16` starts
/// with its unit count, stores the UTF-16 units, then a NUL and 4-byte
/// padding. Only ASCII names occur in the service-manager parcels.
fn name_before(payload: &[u8], end: usize) -> Option<Name> {
    let mut units = [0_u16; LOCAL_NAME_UNITS];
    for len in 0..LOCAL_NAME_UNITS {
        let field = 4 + len * 2 + 2;
        let pad = (4 - (len * 2 + 2) % 4) % 4;
        let total = field + pad;
        let Some(start) = end.checked_sub(total) else {
            continue;
        };
        if start + 4 > payload.len() || end > payload.len() {
            continue;
        }
        if u32::from_le_bytes(payload[start..start + 4].try_into().unwrap()) as usize != len {
            continue;
        }
        let mut ok = true;
        for i in 0..len {
            let at = start + 4 + i * 2;
            let unit = u16::from_le_bytes(payload[at..at + 2].try_into().unwrap());
            if !(0x20..=0x7e).contains(&unit) {
                ok = false;
                break;
            }
            units[i] = unit;
        }
        let nul = start + 4 + len * 2;
        if !ok || payload[nul] != 0 || payload[nul + 1] != 0 {
            continue;
        }
        return Name::from_units(&units[..len]);
    }
    None
}

fn parse_add_service(
    payload: &[u8],
    offsets: &[u8],
) -> Option<(Name, Option<(u32, u64, u64)>)> {
    let at = u64::from_le_bytes(offsets[0..8].try_into().ok()?) as usize;
    let mut reader = ParcelReader::new_at(payload, at);
    let object = reader.read_object_full()?;
    let name = name_before(payload, at)?;
    Some((name, Some(object)))
}

fn parse_local_at(payload: &[u8], offset: usize, want_object: bool)
    -> Option<(Name, Option<(u32, u64, u64)>)> {
    let mut reader = ParcelReader::new_at(payload, offset);
    let mut descriptor = [0_u16; LOCAL_NAME_UNITS];
    reader.read_string16(&mut descriptor)?;
    let mut units = [0_u16; LOCAL_NAME_UNITS];
    let len = reader.read_name16(&mut units)?;
    let name = Name::from_units(&units[..len])?;
    let object = if want_object {
        Some(reader.read_object_full()?)
    } else {
        None
    };
    Some((name, object))
}

fn parse_local(payload: &[u8], want_object: bool) -> Option<(Name, Option<(u32, u64, u64)>)> {
    // `Parcel::writeInterfaceToken` prefixes the descriptor with a strict-mode
    // policy word; the AIDL probe parcels start directly at the descriptor.
    // Try the real-libbinder layout first, then the probe layouts.
    for offset in [4usize, 0, 8, 12] {
        if let Some(parsed) = parse_local_at(payload, offset, want_object) {
            return Some(parsed);
        }
    }
    None
}

/// Finds the `byte[128] name` field of an AIDL `allocate2` request and reads
/// the fields that follow it. The parcel begins with the interface token, so
/// scan aligned positions for the array length 128 and validate the plausible
/// width/height/layer window.
fn parse_allocate2(payload: &[u8]) -> Option<(u32, u32, u32, i32, u64)> {
    let mut pos = 0usize;
    while pos + 156 <= payload.len() {
        if u32::from_le_bytes(payload[pos..pos + 4].try_into().ok()?) == 128 {
            let width = i32::from_le_bytes(payload[pos + 132..pos + 136].try_into().ok()?);
            let height = i32::from_le_bytes(payload[pos + 136..pos + 140].try_into().ok()?);
            let layer = i32::from_le_bytes(payload[pos + 140..pos + 144].try_into().ok()?);
            let format = i32::from_le_bytes(payload[pos + 144..pos + 148].try_into().ok()?);
            let usage = u64::from_le_bytes(payload[pos + 148..pos + 156].try_into().ok()?);
            if width > 0
                && width <= 16384
                && height > 0
                && height <= 16384
                && layer > 0
                && layer <= 16
                && format >= 0
                && format < 0x10000
            {
                return Some((width as u32, height as u32, layer as u32, format, usage));
            }
        }
        pos += 4;
    }
    None
}

/// AIDL `AllocationResult` reply: status, size-prefixed AllocationResult,
/// stride, one non-null NativeHandle with zero FDs and 12 metadata ints.
fn reply_alloc_result(
    seq: u64,
    code: u32,
    stride: u32,
    width: u32,
    height: u32,
    layer: u32,
    format: i32,
    usage: u64,
    size: u64,
    id: u32,
) -> bool {
    let mut payload = [0_u8; 256];
    let put = |payload: &mut [u8; 256], at: &mut usize, value: i32| {
        payload[*at..*at + 4].copy_from_slice(&value.to_le_bytes());
        *at += 4;
    };
    let mut at = 0usize;
    put(&mut payload, &mut at, 0); // status NO_EXCEPTION
    put(&mut payload, &mut at, 1); // non-null AllocationResult presence
    let ar_start = at;
    put(&mut payload, &mut at, 0); // AllocationResult size placeholder
    put(&mut payload, &mut at, stride as i32);
    put(&mut payload, &mut at, 1); // buffers count
    put(&mut payload, &mut at, 1); // non-null NativeHandle presence
    let nh_start = at;
    put(&mut payload, &mut at, 0); // NativeHandle size placeholder
    put(&mut payload, &mut at, 0); // fds count = 0
    put(&mut payload, &mut at, 12); // ints count
    let ints: [i32; 12] = [
        0x5347_5241, // magic
        width as i32,
        height as i32,
        format,
        layer as i32,
        (usage & 0xffff_ffff) as i32,
        (usage >> 32) as i32,
        stride as i32,
        (size & 0xffff_ffff) as i32,
        (size >> 32) as i32,
        id as i32,
        0,
    ];
    for value in ints {
        put(&mut payload, &mut at, value);
    }
    let nh_size = (at - nh_start) as i32;
    payload[nh_start..nh_start + 4].copy_from_slice(&nh_size.to_le_bytes());
    let ar_size = (at - ar_start) as i32;
    payload[ar_start..ar_start + 4].copy_from_slice(&ar_size.to_le_bytes());
    reply_pair(seq, code, &payload[..at])
}

/// Replies to a service lookup. A non-null binder is a 24-byte
/// `flat_binder_object` inside the parcel, and libbinder only accepts a
/// non-null object when its offset appears in the parcel's offsets table.
fn reply_service(seq: u64, code: u32, handle: Option<u32>) -> bool {
    let mut payload = [0_u8; 64];
    let Some(len) = write_service_reply(code, handle, &mut payload) else {
        return false;
    };
    let mut offsets = [0_u8; 8];
    let offsets_len = match (code, handle) {
        (_, None) => 0,
        (GET_SERVICE | CHECK_SERVICE, Some(_)) => {
            offsets.copy_from_slice(&4_u64.to_le_bytes());
            8
        }
        (GET_SERVICE2 | CHECK_SERVICE2, Some(_)) => {
            offsets.copy_from_slice(&20_u64.to_le_bytes());
            8
        }
        _ => 0,
    };
    let mut out = [0_u8; android_proto::MAX_PAYLOAD];
    let len = {
        let mut writer = ReadWriter::new(&mut out);
        if writer.status(BR_TRANSACTION_COMPLETE).is_err() {
            return false;
        }
        let data = TransactionData {
            code,
            ..Default::default()
        };
        if writer
            .transaction(BR_REPLY, data, &payload[..len], &offsets[..offsets_len])
            .is_err()
        {
            return false;
        }
        writer.len()
    };
    syscall::port_reply(seq, &out[..len])
}

/// True when `payload` contains the UTF-16 encoding of `text` (ASCII only).
fn payload_has_utf16(payload: &[u8], text: &[u8]) -> bool {
    let mut needle = [0_u8; 128];
    if text.len() * 2 > needle.len() {
        return false;
    }
    for (i, &byte) in text.iter().enumerate() {
        needle[i * 2] = byte;
        needle[i * 2 + 1] = 0;
    }
    let n = text.len() * 2;
    payload.windows(n).any(|window| window == &needle[..n])
}

fn trace_log(bytes: &[u8]) {
    if TRACE {
        syscall::klog(bytes);
    }
}

fn dbg3(tag: &[u8], a: u64, b: u64, c: u64) {
    if !TRACE {
        return;
    }
    let mut out = [0u8; 64];
    let mut at = 0usize;
    for &x in tag { if at < out.len() { out[at] = x; at += 1; } }
    for v in [a, b, c] {
        if at < out.len() { out[at] = b' '; at += 1; }
        let mut d = [0u8; 20];
        let mut n = 0usize;
        let mut x = v;
        if x == 0 { d[0] = b'0'; n = 1; } else { while x != 0 { d[n] = b'0' + (x % 10) as u8; n += 1; x /= 10; } }
        while n > 0 { n -= 1; if at < out.len() { out[at] = d[n]; at += 1; } }
    }
    if at < out.len() { out[at] = b'\r'; at += 1; }
    if at < out.len() { out[at] = b'\n'; at += 1; }
    syscall::klog(&out[..at]);
}

fn klog_dec(prefix: &[u8], value: u64) {
    if !TRACE {
        return;
    }
    let mut out = [0u8; 48];
    let mut at = 0usize;
    for &b in prefix { if at < out.len() { out[at] = b; at += 1; } }
    let mut d = [0u8; 10];
    let mut n = 0usize;
    let mut v = value;
    if v == 0 { d[0] = b'0'; n = 1; } else { while v != 0 { d[n] = b'0' + (v % 10) as u8; n += 1; v /= 10; } }
    while n > 0 { n -= 1; if at < out.len() { out[at] = d[n]; at += 1; } }
    if at < out.len() { out[at] = b'\r'; at += 1; }
    if at < out.len() { out[at] = b'\n'; at += 1; }
    trace_log(&out[..at]);
}

/// Acknowledges a oneway transaction with only `BR_TRANSACTION_COMPLETE`.
fn reply_complete(seq: u64) -> bool {
    let mut out = [0_u8; 16];
    let len = {
        let mut writer = ReadWriter::new(&mut out);
        if writer.status(BR_TRANSACTION_COMPLETE).is_err() {
            return false;
        }
        writer.len()
    };
    syscall::port_reply(seq, &out[..len])
}

fn reply_pair(seq: u64, code: u32, payload: &[u8]) -> bool {
    let mut out = [0_u8; android_proto::MAX_PAYLOAD];
    let len = {
        let mut writer = ReadWriter::new(&mut out);
        if writer.status(BR_TRANSACTION_COMPLETE).is_err() {
            return false;
        }
        let data = TransactionData {
            code,
            ..Default::default()
        };
        if writer.transaction(BR_REPLY, data, payload, &[]).is_err() {
            return false;
        }
        writer.len()
    };
    syscall::port_reply(seq, &out[..len])
}

/// Replies to a call that passed a local binder object to the context
/// manager. The owner must receive `BR_INCREFS` and `BR_ACQUIRE` before the
/// `BR_REPLY` in the same read buffer: libbinder then takes the remote strong
/// reference on its own thread before `addService` returns, so the caller's
/// temporary `sp<IBinder>` can be dropped safely.
fn reply_pair_with_refs(
    seq: u64,
    code: u32,
    payload: &[u8],
    weak: u64,
    cookie: u64,
) -> bool {
    let mut out = [0_u8; 512];
    let mut at = 0usize;
    if weak != 0 && cookie != 0 {
        out[at..at + 4].copy_from_slice(&BR_INCREFS.to_le_bytes());
        out[at + 4..at + 12].copy_from_slice(&weak.to_le_bytes());
        out[at + 12..at + 20].copy_from_slice(&cookie.to_le_bytes());
        at += 20;
        out[at..at + 4].copy_from_slice(&BR_ACQUIRE.to_le_bytes());
        out[at + 4..at + 12].copy_from_slice(&weak.to_le_bytes());
        out[at + 12..at + 20].copy_from_slice(&cookie.to_le_bytes());
        at += 20;
    }
    let rest = {
        let mut writer = ReadWriter::new(&mut out[at..]);
        if writer.status(BR_TRANSACTION_COMPLETE).is_err() {
            return false;
        }
        let data = TransactionData {
            code,
            ..Default::default()
        };
        if writer.transaction(BR_REPLY, data, payload, &[]).is_err() {
            return false;
        }
        writer.len()
    };
    syscall::port_reply(seq, &out[..at + rest])
}

/// A tiny builder for AIDL reply parcels. Parcelables are self-sized: the
/// size word counts itself and every field, and `Parcel::readParcelable`
/// seeks exactly that far.
struct ReplyBuf {
    buf: [u8; 512],
    at: usize,
}

impl ReplyBuf {
    const fn new() -> Self {
        Self { buf: [0; 512], at: 0 }
    }

    fn i32(&mut self, value: i32) {
        let bytes = value.to_le_bytes();
        self.buf[self.at..self.at + 4].copy_from_slice(&bytes);
        self.at += 4;
    }

    fn i64(&mut self, value: i64) {
        let bytes = value.to_le_bytes();
        self.buf[self.at..self.at + 8].copy_from_slice(&bytes);
        self.at += 8;
    }

    fn f32(&mut self, value: f32) {
        self.i32(value.to_bits() as i32);
    }

    fn boolean(&mut self, value: bool) {
        self.i32(if value { 1 } else { 0 });
    }

    /// AIDL `String`: UTF-16 length including the NUL, then the code units.
    fn string(&mut self, value: &str) {
        let units = value.encode_utf16().count() + 1;
        self.i32(units as i32);
        for unit in value.encode_utf16() {
            self.buf[self.at..self.at + 2].copy_from_slice(&unit.to_le_bytes());
            self.at += 2;
        }
        self.buf[self.at..self.at + 2].copy_from_slice(&0_u16.to_le_bytes());
        self.at += 2;
        // Parcel::writeInplace pads the UTF-16 payload to a 4-byte boundary;
        // readString16Inplace uses pad_size(len) and rejects an unpadded tail.
        while self.at % 4 != 0 {
            self.buf[self.at] = 0;
            self.at += 1;
        }
    }

    fn begin(&mut self) -> usize {
        let start = self.at;
        self.i32(0);
        start
    }

    fn end(&mut self, start: usize) {
        let size = (self.at - start) as i32;
        let bytes = size.to_le_bytes();
        self.buf[start..start + 4].copy_from_slice(&bytes);
    }

    /// presence word plus a sized parcelable body.
    fn parcelable(&mut self, body: impl FnOnce(&mut Self)) {
        self.i32(1);
        let start = self.begin();
        body(self);
        self.end(start);
    }
}

fn display_mode(w: &mut ReplyBuf) {
    w.i32(1); // id
    w.parcelable(|size| {
        size.i32(1280);
        size.i32(800);
    });
    w.f32(160.0); // xDpi
    w.f32(160.0); // yDpi
    w.i32(0); // supportedHdrTypes
    w.f32(60.0); // peakRefreshRate
    w.f32(60.0); // vsyncRate
    w.i64(0); // appVsyncOffset
    w.i64(0); // sfVsyncOffset
    w.i64(0); // presentationDeadline
    w.i32(-1); // group
    w.i32(0);
}

fn refresh_range(w: &mut ReplyBuf) {
    w.f32(60.0);
    w.f32(60.0);
}

fn refresh_ranges(w: &mut ReplyBuf) {
    w.parcelable(refresh_range);
    w.parcelable(refresh_range);
}

/// Writes an OK status word followed by `body` (the method's return value).
fn reply_return(seq: u64, code: u32, body: &ReplyBuf) -> bool {
    let mut payload = [0_u8; 520];
    payload[0..4].copy_from_slice(&0_i32.to_le_bytes());
    payload[4..4 + body.at].copy_from_slice(&body.buf[..body.at]);
    reply_pair(seq, code, &payload[..4 + body.at])
}

/// A void AIDL reply is just the OK status word.
fn reply_status_ok(seq: u64, code: u32) -> bool {
    reply_pair(seq, code, &0_i32.to_le_bytes())
}

/// Writes a 24-byte `flat_binder_object` carrying a handle.
fn put_handle(payload: &mut [u8], at: usize, handle: u32) {
    payload[at..at + 4].copy_from_slice(&0x7368_2a85_u32.to_le_bytes()); // HANDLE
    payload[at + 4..at + 8].copy_from_slice(&0_u32.to_le_bytes());
    payload[at + 8..at + 16].copy_from_slice(&u64::from(handle).to_le_bytes());
    payload[at + 16..at + 24].copy_from_slice(&0_u64.to_le_bytes());
}

fn put_str(payload: &mut [u8], mut at: usize, value: &str) -> usize {
    let units: usize = value.encode_utf16().count() + 1;
    payload[at..at + 4].copy_from_slice(&(units as i32).to_le_bytes());
    at += 4;
    for unit in value.encode_utf16() {
        payload[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        at += 2;
    }
    payload[at..at + 2].copy_from_slice(&0_u16.to_le_bytes());
    at += 2;
    // Parcel::writeInplace pads strings to a 4-byte boundary; the next field
    // is read from the aligned position.
    while at % 4 != 0 {
        payload[at] = 0;
        at += 1;
    }
    at
}

/// Replies with a payload plus an offsets table (AIDL parcels that contain
/// binder objects must list their positions).
fn reply_with_offsets(seq: u64, code: u32, payload: &[u8], offsets: &[u64]) -> bool {
    let mut table = [0_u8; 32];
    if offsets.len() * 8 > table.len() {
        return false;
    }
    for (index, offset) in offsets.iter().enumerate() {
        table[index * 8..index * 8 + 8].copy_from_slice(&offset.to_le_bytes());
    }
    let mut out = [0_u8; android_proto::MAX_PAYLOAD];
    let len = {
        let mut writer = ReadWriter::new(&mut out);
        if writer.status(BR_TRANSACTION_COMPLETE).is_err() {
            return false;
        }
        let data = TransactionData { code, ..Default::default() };
        if writer
            .transaction(BR_REPLY, data, payload, &table[..offsets.len() * 8])
            .is_err()
        {
            return false;
        }
        writer.len()
    };
    syscall::port_reply(seq, &out[..len])
}

/// AIDL `CreateSurfaceResult` reply.
///
/// AIDL return values go through `Parcel::readParcelable`/`writeData`, which
/// prefixes the size-prefixed parcelable body with a non-null flag word.
fn reply_create_surface(seq: u64, code: u32, layer: u32) -> bool {
    let mut payload = [0_u8; 128];
    payload[0..4].copy_from_slice(&0_i32.to_le_bytes()); // no exception
    payload[4..8].copy_from_slice(&1_i32.to_le_bytes()); // non-null parcelable
    put_handle(&mut payload, 12, layer);
    // Parcel::finishFlattenBinder appends the binder's stability level
    // (SYSTEM = 0b001100) right after the flat object.
    payload[36..40].copy_from_slice(&12_i32.to_le_bytes());
    let mut at = 40;
    payload[at..at + 4].copy_from_slice(&1_i32.to_le_bytes()); // layerId
    at += 4;
    at = put_str(&mut payload, at, "SurfaceLayer");
    payload[at..at + 4].copy_from_slice(&0_i32.to_le_bytes()); // transformHint
    at += 4;
    payload[8..12].copy_from_slice(&((at - 8) as i32).to_le_bytes());
    reply_with_offsets(seq, code, &payload[..at], &[12])
}

/// AIDL `WindowInfosListenerInfo`: { long listenerId; IWindowInfosPublisher }.
fn reply_window_infos_listener(seq: u64, code: u32, publisher: u32) -> bool {
    let mut payload = [0_u8; 96];
    payload[0..4].copy_from_slice(&0_i32.to_le_bytes()); // no exception
    payload[4..8].copy_from_slice(&1_i32.to_le_bytes()); // non-null parcelable
    payload[12..20].copy_from_slice(&1_i64.to_le_bytes()); // listenerId
    put_handle(&mut payload, 20, publisher);
    payload[44..48].copy_from_slice(&12_i32.to_le_bytes()); // stability
    let at = 48;
    payload[8..12].copy_from_slice(&((at - 8) as i32).to_le_bytes());
    reply_with_offsets(seq, code, &payload[..at], &[20])
}

/// Finds the first local binder object in an AIDL parcel.
///
/// The offsets table points at each `flat_binder_object`; a callback argument
/// is a `BINDER_TYPE_BINDER` whose `binder` field is the owner's `BBinder*`.
fn first_binder(payload: &[u8], offsets: &[u8]) -> Option<(u64, u64)> {
    let mut index = 0;
    while index + 8 <= offsets.len() {
        let at = u64::from_le_bytes(offsets[index..index + 8].try_into().ok()?) as usize;
        if at + 24 <= payload.len() {
            let kind = u32::from_le_bytes(payload[at..at + 4].try_into().ok()?);
            if kind == FLAT_TYPE_BINDER {
                let binder =
                    u64::from_le_bytes(payload[at + 8..at + 16].try_into().ok()?);
                let cookie =
                    u64::from_le_bytes(payload[at + 16..at + 24].try_into().ok()?);
                if binder != 0 {
                    return Some((binder, cookie));
                }
            }
        }
        index += 8;
    }
    None
}

/// Builds a one-way `BR_TRANSACTION` addressed to a local object in `task`.
fn build_oneway(
    code: u32,
    target: u64,
    cookie: u64,
    payload: &[u8],
    out: &mut [u8],
) -> Option<usize> {
    let mut delivered = TransactionData::default();
    delivered.code = code;
    delivered.flags = TF_ONE_WAY;
    delivered.target = target;
    delivered.cookie = cookie;
    let mut writer = ReadWriter::new(out);
    writer
        .transaction(BR_TRANSACTION, delivered, payload, &[])
        .ok()?;
    Some(writer.len())
}

/// AIDL `HealthInfo`, in declaration order. Zero/-1 values are a plausible
/// docked device: AC online, battery absent, level 100 so nothing shuts down.
fn health_info(w: &mut ReplyBuf) {
    let start = w.begin();
    w.boolean(true); // chargerAcOnline
    w.boolean(false); // chargerUsbOnline
    w.boolean(false); // chargerWirelessOnline
    w.boolean(false); // chargerDockOnline
    w.i32(0); // maxChargingCurrentMicroamps
    w.i32(0); // maxChargingVoltageMicrovolts
    w.i32(2); // BatteryStatus.CHARGING
    w.i32(2); // BatteryHealth.GOOD
    w.boolean(false); // batteryPresent
    w.i32(100); // batteryLevel
    w.i32(4000); // batteryVoltageMillivolts
    w.i32(250); // batteryTemperatureTenthsCelsius
    w.i32(0); // batteryCurrentMicroamps
    w.i32(0); // batteryCycleCount
    w.i32(3_000_000); // batteryFullChargeUah
    w.i32(3_000_000); // batteryChargeCounterUah
    w.string("Li-ion"); // batteryTechnology
    w.i32(0); // batteryCurrentAverageMicroamps
    w.i32(0); // diskStats count
    w.i32(0); // storageInfos count
    w.i32(-1); // BatteryCapacityLevel.UNSUPPORTED
    w.i64(-1); // batteryChargeTimeToFullNowSeconds
    w.i32(0); // batteryFullChargeDesignCapacityUah
    w.i32(1); // BatteryChargingState.NORMAL
    w.i32(1); // BatteryChargingPolicy.DEFAULT
    w.i32(0); // batteryHealthData: null
    w.i32(0); // hingeInfos count
    w.end(start);
}

/// Answers `INTERFACE_TRANSACTION` with a String16 descriptor.
fn reply_descriptor(seq: u64, code: u32, descriptor: &[u8]) -> bool {
    let Some(name) = Name::from_ascii(descriptor) else {
        return false;
    };
    let mut payload = [0_u8; 160];
    let len = {
        let mut writer = ParcelWriter::new(&mut payload);
        let Some(()) = writer.write_string16(&name) else {
            return false;
        };
        writer.len()
    };
    reply_pair(seq, code, &payload[..len])
}

/// Completes the sender's ioctl with any `BR_INCREFS`/`BR_ACQUIRE` commands
/// collected while translating its outgoing parcel, followed by `status`.
fn send_ack_with_refs(seq: u64, status: u32, refs_used: usize) -> bool {
    if refs_used + 4 > QCAP {
        return false;
    }
    let out = unsafe { scratch_refs() };
    out[refs_used..refs_used + 4].copy_from_slice(&status.to_le_bytes());
    syscall::port_reply(seq, &out[..refs_used + 4])
}

fn reply_status(seq: u64, status: u32) -> bool {
    let mut out = [0_u8; 8];
    let len = {
        let mut writer = ReadWriter::new(&mut out);
        if writer.status(status).is_err() {
            return false;
        }
        writer.len()
    };
    syscall::port_reply(seq, &out[..len])
}

fn build_transaction(
    data: &TransactionData,
    payload: &[u8],
    offsets: &[u8],
    target: u64,
    cookie: u64,
    out: &mut [u8],
) -> Option<usize> {
    let mut delivered = *data;
    delivered.target = target;
    delivered.cookie = cookie;
    let mut writer = ReadWriter::new(out);
    writer
        .transaction(BR_TRANSACTION, delivered, payload, offsets)
        .ok()?;
    Some(writer.len())
}

fn build_reply(
    data: &TransactionData,
    payload: &[u8],
    offsets: &[u8],
    out: &mut [u8],
) -> Option<usize> {
    let mut reply = *data;
    reply.target = 0;
    let mut writer = ReadWriter::new(out);
    writer.transaction(BR_REPLY, reply, payload, offsets).ok()?;
    Some(writer.len())
}

static mut ROUTER: *mut Router = core::ptr::null_mut();

#[no_mangle]
#[link_section = ".text._start"]
pub extern "C" fn _start(_silverd_id: u64) -> ! {
    for _ in 0..100 {
        if syscall::register(SERVICE_NAME) {
            break;
        }
        syscall::sleep(200);
    }
    trace_log(b"BINDERD: ready\r\n");

    unsafe {
        SCRATCH_PAYLOAD = map_big::<[u8; QCAP]>();
        SCRATCH_OFFSETS = map_big::<[u8; QCAP]>();
        SCRATCH_OUT = map_big::<[u8; QCAP]>();
        SCRATCH_REFS = map_big::<[u8; QCAP]>();
        PORT_REQUEST = map_big::<[u8; PORT_BUFFER]>();
        ROUTER = map_big::<Router>();
    }

    let mut broker = Broker::new();
    let _ = broker.register(ECHO_HANDLE, 0, echo as Handler);
    if let Some(name) = Name::from_ascii(b"android.echo") {
        let _ = broker.add_service(name, ECHO_HANDLE);
    }
    if selftest(&mut broker) {
        trace_log(b"BINDERD: SELFTEST PASS\r\n");
    } else {
        trace_log(b"BINDERD: SELFTEST FAIL\r\n");
    }

    // Attaching the port makes `/dev/binder` forward uapi buffers here.
    let port_attached = syscall::port_attach();
    if port_attached {
        trace_log(b"BINDERD: port attached\r\n");
    }

    let mut reassembler = Reassembler::new();
    let port_request = unsafe { port_request() };
    // A looper thread with nothing to write blocks in the ioctl waiting for
    // commands. Park its sequence instead of answering NOOP (which would make
    // libbinder spin); a later transaction completes it. The kernel abandons a
    // parked sequence after its wait timeout, and the entry is replaced on the
    // next fetch from the same task.
    // The router (queue slots are 1 MiB each) is far too large for the user
    // stack or the 8 MiB native image window, so it lives in its own mmap.
    let router = unsafe { &mut *ROUTER };
    router.next_handle = FIRST_LOCAL_HANDLE;
    router.next_buffer_id = 1;
    // Handle 0: libbinder treats a flat object with zero binder/cookie as
    // the null-object shortcut but still resolves it as a proxy for handle 0,
    // so the client always gets a usable binder. Its transactions are routed
    // back here by the IApexService descriptor.
    router.register_synthetic(b"apexservice", 0, b"");
    // Synthetic graphics allocator / mapper for libui's Gralloc5 path.
    let allocator_handle = router.alloc_handle();
    router.register_synthetic(
        b"android.hardware.graphics.allocator.IAllocator/default",
        allocator_handle,
        b"android.hardware.graphics.allocator.IAllocator",
    );
    // `openDeclaredPassthroughHal("mapper", "silver")` first asks whether
    // "mapper/silver" is declared before loading mapper.silver.so.
    let mapper_decl_handle = router.alloc_handle();
    router.register_synthetic(b"mapper/silver", mapper_decl_handle, b"");
    // PowerManagerService's JNI `getSuspendHal()` blocks in
    // AServiceManager_waitForService(...) and asserts the result. There is no
    // init/apexd to publish the suspend APEX, so publish a broker-owned node
    // with a real handle; its INTERFACE_TRANSACTION reply is what the NDK
    // `associateClass` check compares against.
    let surface_flinger_handle = router.alloc_handle();
    router.register_synthetic(
        b"SurfaceFlingerAIDL",
        surface_flinger_handle,
        b"android.gui.ISurfaceComposer",
    );
    // libgui's ComposerServiceAIDL still asks for the legacy name
    // "SurfaceFlinger"; only the AIDL name was published, so the WindowManager
    // path parked in waitForService("SurfaceFlinger") right after
    // setWindowManager. Publish both names for the same interface.
    let surface_flinger_legacy = router.alloc_handle();
    router.register_synthetic(
        b"SurfaceFlinger",
        surface_flinger_legacy,
        b"android.gui.ISurfaceComposer",
    );
    let event_connection = router.alloc_handle();
    router.register_synthetic(
        b"DisplayEventConnection",
        event_connection,
        b"android.gui.IDisplayEventConnection",
    );
    router.event_connection = event_connection;
    let suspend_handle = router.alloc_handle();
    router.register_synthetic(
        b"android.system.suspend.ISystemSuspend/default",
        suspend_handle,
        b"android.system.suspend.ISystemSuspend",
    );
    // Android 16's native clients look the suspend HAL up as
    // `suspend_control` (libbinder ServiceManagerCppClient), while the Java
    // PowerManager JNI uses the fully-qualified VINTF name. Publish both.
    let suspend_cpp_handle = router.alloc_handle();
    router.register_synthetic(
        b"suspend_control",
        suspend_cpp_handle,
        b"android.system.suspend.ISystemSuspend",
    );
    // PowerManagerService also waits for the internal autosuspend controller.
    // No init/apex starts it either, so publish the alias with its AIDL
    // descriptor to keep system_server out of waitForService().
    let suspend_internal_handle = router.alloc_handle();
    router.register_synthetic(
        b"suspend_control_internal",
        suspend_internal_handle,
        b"android.system.suspend.internal.ISuspendControlServiceInternal",
    );
    let surface_client = router.alloc_handle();
    router.register_synthetic(
        b"SurfaceComposerClient",
        surface_client,
        b"android.gui.ISurfaceComposerClient",
    );
    router.surface_client = surface_client;
    let surface_layer = router.alloc_handle();
    router.register_synthetic(b"SurfaceLayer", surface_layer, b"");
    router.surface_layer = surface_layer;
    let window_infos_publisher = router.alloc_handle();
    router.register_synthetic(b"WindowInfosPublisher", window_infos_publisher, b"");
    router.window_infos_publisher = window_infos_publisher;
    // netd is not present in this image. NetworkManagementService blocks in
    // waitForService("network_management") forever otherwise, which stops
    // startOtherServices right after WindowManagerService.
    let vold_handle = router.alloc_handle();
    router.register_synthetic(b"vold", vold_handle, b"android.os.IVold");
    let storaged_handle = router.alloc_handle();
    router.register_synthetic(b"storaged", storaged_handle, b"android.os.IStoraged");
    let dnsresolver_handle = router.alloc_handle();
    router.register_synthetic(b"dnsresolver", dnsresolver_handle, b"android.net.IDnsResolver");
    let audio_handle = router.alloc_handle();
    router.register_synthetic(b"audio", audio_handle, b"android.media.IAudioService");
    let gatekeeper_handle = router.alloc_handle();
    router.register_synthetic(
        b"android.service.gatekeeper.IGateKeeperService",
        gatekeeper_handle,
        b"android.service.gatekeeper.IGateKeeperService",
    );
    let idmap_handle = router.alloc_handle();
    router.register_synthetic(b"idmap", idmap_handle, b"android.os.IIdmap2");
    let incremental_handle = router.alloc_handle();
    router.register_synthetic(
        b"incremental",
        incremental_handle,
        b"android.os.incremental.IIncrementalService",
    );
    let netd_handle = router.alloc_handle();
    router.register_synthetic(b"network_management", netd_handle, b"android.net.INetd");
    let netd_alias = router.alloc_handle();
    router.register_synthetic(b"netd", netd_alias, b"android.net.INetd");
    // BatteryService is the first core service and starts by looking for the
    // health HAL. The framework tries the AIDL interface first and only falls
    // back to HIDL when it is absent, so this one node avoids needing
    // hwbinder/hwservicemanager for the whole bring-up.
    let health_handle = router.alloc_handle();
    router.register_synthetic(
        b"android.hardware.health.IHealth/default",
        health_handle,
        b"android.hardware.health.IHealth",
    );
    // statsd is absent. UriGrantsManagerService.onBootPhase(500) calls
    // StatsManager.setPullAtomCallback, which dereferences the binder from
    // StatsServiceManager's getStatsManagerServiceRegisterer() and NPEs when it is null, taking
    // system_server down at the PHASE_SYSTEM_SERVICES_READY boundary.
    let stats_handle = router.alloc_handle();
    router.register_synthetic(
        b"statsmanager",
        stats_handle,
        b"android.os.IStatsManagerService",
    );
    // StatsCompanionService's generated Registerer waits for the native
    // statsd daemon under the binder name "stats" (interface IStatsd).
    // Publishing it stops the one-second wait loop that blocked SystemUI's
    // main thread long enough for an ANR kill at boot.
    let statsd_handle = router.alloc_handle();
    router.register_synthetic(
        b"stats",
        statsd_handle,
        b"android.os.IStatsd",
    );
    // Tethering runs in its own APEX process, which this image does not start.
    // TetheringManager.registerTetheringEventCallback otherwise polls
    // ServiceManager.getService("tethering") forever and floods the log.
    let tethering_handle = router.alloc_handle();
    router.register_synthetic(
        b"tethering",
        tethering_handle,
        b"android.net.ITetheringConnector",
    );
    // CameraManagerGlobal retries ServiceManager.getService("media.camera")
    // every second when the native camera service is absent, from both
    // system_server and app processes. A synthetic service that reports zero
    // cameras and an empty addListener() status array marks the client as
    // connected, stopping the retry loop.
    let camera_handle = router.alloc_handle();
    router.register_synthetic(
        b"media.camera",
        camera_handle,
        b"android.hardware.ICameraService",
    );
    // AServiceManager_waitForService("media.player") blocks for seconds when
    // MediaPlayer JNI initialises in system_server and its absence was one of
    // the long stalls counted by Watchdog's pre-watchdog. Publish a dummy so
    // the lookup returns immediately; void calls succeed and other replies are
    // empty parcels.
    let media_player_handle = router.alloc_handle();
    router.register_synthetic(
        b"media.player",
        media_player_handle,
        b"android.media.IMediaPlayerService",
    );
    // Native AudioSystem (libaudioclient) looks up the policy/flinger AIDL
    // services. ExternalCaptureStateTracker's JNI init asserts when
    // media.audio_policy is absent, so publish dummy nodes that answer calls
    // with an OK status. Java-side AudioService already uses "audio".
    let audio_policy_handle = router.alloc_handle();
    router.register_synthetic(
        b"media.audio_policy",
        audio_policy_handle,
        b"android.media.IAudioPolicyService",
    );
    let audio_flinger_handle = router.alloc_handle();
    router.register_synthetic(
        b"media.audio_flinger",
        audio_flinger_handle,
        b"android.media.IAudioFlingerService",
    );
    loop {
        while let Some(dead) = syscall::port_death() {
            router.on_process_death(dead);
        }
        if port_attached {
            let mut sender = 0_u64;
            if let Some((seq, length)) = syscall::port_fetch_id(&mut port_request[..], &mut sender) {
                if length == 0 {
                    let _ = router.on_empty_read(sender, seq);
                    continue;
                }
                if router.dispatch(seq, sender, &port_request[..length]) {
                    continue;
                }
                let mut read = [0_u8; android_proto::MAX_PAYLOAD];
                let mut len = match broker.write_read(&port_request[..length], &mut read) {
                    Ok(len) => len,
                    Err(_) => 0,
                };
                if len == 0 {
                    // A request that expects a read must still get one command
                    // back; an empty reply leaves libbinder's mIn untouched and
                    // makes the next ioctl look like a broken driver.
                    read[0..4].copy_from_slice(&BR_NOOP.to_le_bytes());
                    len = 4;
                }
                let _ = syscall::port_reply(seq, &read[..len]);
                continue;
            }
        }

        let mut message = ipc::Message::new(0, &[]);
        if syscall::receive_timeout(&mut message, 0).is_err() {
            syscall::sleep(5);
            continue;
        }
        let Ok(frame) = android_proto::Frame::decode(&message.payload) else {
            continue;
        };
        let Ok(Some((kind, txn))) = reassembler.push(&frame) else {
            continue;
        };
        if kind != Kind::Binder {
            continue;
        }
        let mut read = [0_u8; android_proto::MAX_PAYLOAD];
        let reply = match broker.write_read(reassembler.payload(), &mut read) {
            Ok(len) => &read[..len],
            Err(_) => &[][..],
        };
        let mut chunk = [0_u8; android_proto::FRAME_LEN];
        let mut offset = 0;
        loop {
            let Ok(next) =
                android_proto::next_frame(Kind::Binder, txn, reply, offset, &mut chunk)
            else {
                break;
            };
            let _ = syscall::send(message.sender, &ipc::Message::new(0, &chunk));
            if next >= reply.len() {
                break;
            }
            offset = next;
        }
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("wfe", options(nomem, nostack)) };
    }
}
