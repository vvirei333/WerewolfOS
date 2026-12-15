//! AOSP `IServiceManager` protocol for the Phase 6 shim.
//!
//! The context manager is binder handle 0. Its transactions carry AOSP
//! `Parcel` payloads: the interface descriptor and every service name are
//! UTF-16 strings with a 4-byte length prefix, and a returned service is a
//! `flat_binder_object` of type `HANDLE`.
//!
//! This module implements the wire subset a client needs to reach the
//! servicemanager:
//!
//! | code | transaction        |
//! |------|--------------------|
//! | 1    | `getService`       |
//! | 2    | `checkService`     |
//! | 3    | `addService`       |
//! | 4    | `listServices`     |
//!
//! It is transport-agnostic and allocation-free: [`ServiceManager::transact`]
//! reads a parcel and writes the reply parcel into a caller slice, so the same
//! code runs under host tests and behind `/dev/binder`.

#![allow(dead_code)]

// Transaction codes follow the current stable AIDL IServiceManager order
// (getService, getService2, checkService, checkService2, addService,
// listServices, ...). Older shims used the pre-getService2 numbering.
pub const GET_SERVICE: u32 = 1;
pub const GET_SERVICE2: u32 = 2;
pub const CHECK_SERVICE: u32 = 3;
pub const CHECK_SERVICE2: u32 = 4;
pub const ADD_SERVICE: u32 = 5;
/// `IServiceManager.registerForNotifications` (void). A missing apexd makes
/// clients wait on a declared service; answering NO_EXCEPTION is enough for
/// the wait to be retried instead of failing with FAILED_TRANSACTION.
pub const REGISTER_FOR_NOTIFICATIONS: u32 = 7;
/// `IServiceManager.listServices` (String[]) and `getServiceDebugInfo`
/// (ServiceDebugInfo[]). Both are informational; an empty typed array is a
/// valid answer and keeps the Watchdog from logging FAILED_TRANSACTION.
pub const LIST_SERVICES_CALL: u32 = 6;
pub const GET_SERVICE_DEBUG_INFO: u32 = 16;
pub const LIST_SERVICES: u32 = 6;
/// `IServiceManager.unregisterForNotifications` (void).
pub const UNREGISTER_FOR_NOTIFICATIONS: u32 = 8;
/// `IServiceManager.registerClientCallback(String, IBinder, IClientCallback)`
/// (void). AidlLazyServiceRegistrar calls this right after addService; a
/// FAILED_TRANSACTION there makes the service (e.g. artd) exit immediately.
pub const REGISTER_CLIENT_CALLBACK: u32 = 14;
/// `IServiceManager.tryUnregisterService(String, IBinder)` (void).
pub const TRY_UNREGISTER_SERVICE: u32 = 15;
/// `IServiceManager.getDeclaredInstances(String)` (String[]). Returning an
/// empty array is valid; a missing reply made
/// ServiceManager.getDeclaredInstances throw DeadObjectException inside
/// AuthService's fingerprint registration.
pub const GET_DECLARED_INSTANCES: u32 = 10;
/// `IServiceManager.updatableViaApex(String)` (nullable String).
pub const UPDATABLE_VIA_APEX: u32 = 11;
/// `IServiceManager.getUpdatableNames(String)` (String[]).
pub const GET_UPDATABLE_NAMES: u32 = 12;
/// `IServiceManager.getConnectionInfo(String)` (nullable ConnectionInfo).
pub const GET_CONNECTION_INFO: u32 = 13;

pub const MAX_NAME_UNITS: usize = 64;
pub const MAX_SERVICES: usize = 16;

/// `flat_binder_object` type for a remote handle.
const FLAT_TYPE_HANDLE: u32 = crate::binder_uapi::FLAT_TYPE_HANDLE;
const FLAT_TYPE_BINDER: u32 = crate::binder_uapi::FLAT_TYPE_BINDER;
/// `android::internal::Stability::Level::SYSTEM` (0b001100). A servicemanager
/// reply must declare a known level; UNDECLARED (0) is rejected by libbinder.
const STABILITY_SYSTEM: i32 = 0b001100;

/// A service name, stored as UTF-16 to match the AOSP parcel exactly. The
/// shim accepts ASCII service names, which is what AOSP and HALs use.
#[derive(Copy, Clone, Eq, PartialEq)]
pub struct Name {
    len: u8,
    units: [u16; MAX_NAME_UNITS],
}

pub const EMPTY_NAME: Name = Name {
    len: 0,
    units: [0; MAX_NAME_UNITS],
};

impl Name {
    pub fn from_ascii(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > MAX_NAME_UNITS {
            return None;
        }
        let mut units = [0_u16; MAX_NAME_UNITS];
        for (index, &byte) in bytes.iter().enumerate() {
            if !byte.is_ascii() {
                return None;
            }
            units[index] = u16::from(byte);
        }
        Some(Self {
            len: bytes.len() as u8,
            units,
        })
    }

    pub fn from_units(units: &[u16]) -> Option<Self> {
        if units.is_empty() || units.len() > MAX_NAME_UNITS {
            return None;
        }
        let mut out = [0_u16; MAX_NAME_UNITS];
        out[..units.len()].copy_from_slice(units);
        Some(Self {
            len: units.len() as u8,
            units: out,
        })
    }

    pub fn units(&self) -> &[u16] {
        &self.units[..self.len as usize]
    }

}

#[derive(Copy, Clone)]
struct Slot {
    name: Name,
    handle: u32,
    used: bool,
}

const EMPTY_SLOT: Slot = Slot {
    name: EMPTY_NAME,
    handle: 0,
    used: false,
};

pub struct ServiceManager {
    slots: [Slot; MAX_SERVICES],
}

impl ServiceManager {
    pub const fn new() -> Self {
        Self {
            slots: [EMPTY_SLOT; MAX_SERVICES],
        }
    }

    pub fn add(&mut self, name: Name, handle: u32) -> bool {
        if handle == 0 {
            return false;
        }
        if self.slots.iter().any(|slot| slot.used && slot.name == name) {
            return false;
        }
        let Some(slot) = self.slots.iter_mut().find(|slot| !slot.used) else {
            return false;
        };
        *slot = Slot {
            name,
            handle,
            used: true,
        };
        true
    }

    pub fn get(&self, name: Name) -> Option<u32> {
        self.slots
            .iter()
            .find(|slot| slot.used && slot.name == name)
            .map(|slot| slot.handle)
    }

    pub fn list(&self, out: &mut [Name]) -> usize {
        let mut count = 0;
        for slot in self.slots.iter().filter(|slot| slot.used) {
            if count == out.len() {
                break;
            }
            out[count] = slot.name;
            count += 1;
        }
        count
    }

    /// Handles one context-manager transaction. Returns the reply parcel length
    /// written to `out`, or `None` for an unsupported code or malformed parcel.
    pub fn transact(&mut self, code: u32, payload: &[u8], out: &mut [u8]) -> Option<usize> {
        // Stable AIDL interfaces prefix the interface token with a strict-mode
        // policy, a work-source id and the "SYST" magic before the descriptor.
        // Older hand-written parcels start directly with the descriptor.
        const AIDL_MAGIC: [u8; 4] = [0x54, 0x53, 0x59, 0x53];
        let offset = if payload.len() >= 12 && payload[8..12] == AIDL_MAGIC {
            12
        } else {
            0
        };
        let mut reader = ParcelReader::new_at(payload, offset);
        let mut descriptor = [0_u16; MAX_NAME_UNITS];
        // Every call starts with the interface descriptor.
        reader.read_string16(&mut descriptor)?;
        match code {
            GET_SERVICE | CHECK_SERVICE => {
                let mut units = [0_u16; MAX_NAME_UNITS];
                let len = reader.read_string16(&mut units)?;
                let name = Name::from_units(&units[..len])?;
                let handle = self.get(name);
                write_service_reply(code, handle, out)
            }
            GET_SERVICE2 | CHECK_SERVICE2 => {
                let mut units = [0_u16; MAX_NAME_UNITS];
                let len = reader.read_string16(&mut units)?;
                let name = Name::from_units(&units[..len])?;
                let handle = self.get(name);
                // One encoder for both the broker's local replies and this
                // path; the Java `android.os.Service` union needs the
                // parcelable size word that a hand-rolled layout misses.
                write_service_reply(code, handle, out)
            }
            ADD_SERVICE => {
                let mut units = [0_u16; MAX_NAME_UNITS];
                let len = reader.read_string16(&mut units)?;
                let name = Name::from_units(&units[..len])?;
                // The client sends the binder object, then flags and an
                // optional isolation descriptor; the skeleton reads the object.
                let handle = reader.read_object()??;
                if !self.add(name, handle) {
                    return None;
                }
                let mut writer = ParcelWriter::new(out);
                writer.write_i32(0)?;
                Some(writer.len())
            }
            LIST_SERVICES => {
                let mut names = [EMPTY_NAME; MAX_SERVICES];
                let count = self.list(&mut names);
                let mut writer = ParcelWriter::new(out);
                writer.write_i32(0)?; // NO_EXCEPTION
                writer.write_i32(count as i32)?;
                for name in &names[..count] {
                    writer.write_string16(name)?;
                }
                Some(writer.len())
            }
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Parcel reader / writer (the subset servicemanager uses)
// ---------------------------------------------------------------------------

pub struct ParcelReader<'a> {
    buffer: &'a [u8],
    offset: usize,
}

impl<'a> ParcelReader<'a> {
    pub fn new(buffer: &'a [u8]) -> Self {
        Self { buffer, offset: 0 }
    }

    pub fn new_at(buffer: &'a [u8], offset: usize) -> Self {
        Self {
            buffer,
            offset: offset.min(buffer.len()),
        }
    }

    pub fn read_i32(&mut self) -> Option<i32> {
        let bytes = self.take(4)?;
        Some(i32::from_le_bytes(bytes.try_into().unwrap()))
    }

    /// Reads a `string16` into `out`, returning its unit count. `-1` is a null
    /// string and is reported as zero units.
    pub fn read_string16(&mut self, out: &mut [u16]) -> Option<usize> {
        let length = self.read_i32()?;
        if length < 0 {
            return Some(0);
        }
        let units = length as usize;
        if units > out.len() {
            return None;
        }
        for slot in out.iter_mut().take(units) {
            let bytes = self.take(2)?;
            *slot = u16::from_le_bytes(bytes.try_into().unwrap());
        }
        // libbinder writes the terminating NUL (`size + 1` code units) and
        // then pads the whole field to a 4-byte boundary. Omitting the NUL
        // makes `Parcel::readString16Inplace` fail and turns a non-empty
        // reply into an empty vector.
        self.take(2)?;
        let padding = (4 - (units * 2 + 2) % 4) % 4;
        self.take(padding)?;
        Some(units)
    }

    /// Byte at `offset + ahead` without consuming it.
    pub fn peek(&self, ahead: usize) -> Option<u8> {
        self.buffer.get(self.offset.checked_add(ahead)?).copied()
    }

    /// Reads a service name that may be either `string16` (Java clients) or
    /// `@utf8InCpp` (C++ clients). Both start with an int32 length; for ASCII
    /// `string16` the second byte is the zero high byte of the first unit,
    /// while a UTF-8 string stores the next character there.
    pub fn read_name16(&mut self, out: &mut [u16]) -> Option<usize> {
        let length = self.read_i32()?;
        if length < 0 {
            return Some(0);
        }
        let units = length as usize;
        if units > out.len() {
            return None;
        }
        if self.peek(1)? != 0 {
            // utf8InCpp: `units` bytes, then NUL, padded to 4 bytes.
            for slot in out.iter_mut().take(units) {
                *slot = u16::from(self.take(1)?[0]);
            }
            self.take(1)?;
            let padding = (4 - (units + 1) % 4) % 4;
            self.take(padding)?;
            return Some(units);
        }
        for slot in out.iter_mut().take(units) {
            let bytes = self.take(2)?;
            *slot = u16::from_le_bytes(bytes.try_into().unwrap());
        }
        self.take(2)?;
        let padding = (4 - (units * 2 + 2) % 4) % 4;
        self.take(padding)?;
        Some(units)
    }

    /// Reads a `flat_binder_object` without losing its class. A local node
    /// carries a pointer to the owner's BBinder and its cookie; a handle
    /// carries the handle number. Returns `(0, 0, 0)` for a null object.
    pub fn read_object_full(&mut self) -> Option<(u32, u64, u64)> {
        let kind = {
            let bytes = self.take(4)?;
            u32::from_le_bytes(bytes.try_into().unwrap())
        };
        if kind == 0 {
            return Some((0, 0, 0));
        }
        let _flags = self.take(4)?;
        let pointer = {
            let bytes = self.take(8)?;
            u64::from_le_bytes(bytes.try_into().unwrap())
        };
        let cookie = {
            let bytes = self.take(8)?;
            u64::from_le_bytes(bytes.try_into().unwrap())
        };
        Some((kind, pointer, cookie))
    }

    /// Reads a `flat_binder_object`. Returns `Some(None)` for a null object.
    pub fn read_object(&mut self) -> Option<Option<u32>> {
        match self.read_object_full()? {
            (0, _, _) => Some(None),
            (FLAT_TYPE_HANDLE, pointer, _) => Some(Some(pointer as u32)),
            _ => None,
        }
    }

    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let end = self.offset.checked_add(length)?;
        if end > self.buffer.len() {
            return None;
        }
        let slice = &self.buffer[self.offset..end];
        self.offset = end;
        Some(slice)
    }
}

pub struct ParcelWriter<'a> {
    buffer: &'a mut [u8],
    offset: usize,
}

impl<'a> ParcelWriter<'a> {
    pub fn new(buffer: &'a mut [u8]) -> Self {
        Self { buffer, offset: 0 }
    }

    pub fn len(&self) -> usize {
        self.offset
    }

    pub fn write_i32(&mut self, value: i32) -> Option<()> {
        self.put(&value.to_le_bytes())
    }

    pub fn write_string16(&mut self, name: &Name) -> Option<()> {
        let units = name.units();
        self.put(&(units.len() as i32).to_le_bytes())?;
        for unit in units {
            self.put(&unit.to_le_bytes())?;
        }
        // The wire format carries the terminating NUL; `readString16Inplace`
        // reads `size + 1` code units and rejects a string without it.
        self.put(&[0_u8; 2])?;
        let padding = (4 - (units.len() * 2 + 2) % 4) % 4;
        self.put(&[0_u8; 4][..padding])
    }

    /// Writes a remote handle as a `flat_binder_object`, or a null object.
    pub fn write_object(&mut self, handle: Option<u32>) -> Option<()> {
        let Some(handle) = handle else {
            // libbinder's kernel-IPC marshalling always emits a full
            // `flat_binder_object`; a null strong binder is type BINDER with
            // zero `binder`/`cookie`, not a bare int32. `readObject` detects
            // it through that pair and consumes 24 bytes.
            self.put(&FLAT_TYPE_BINDER.to_le_bytes())?;
            self.put(&0_u32.to_le_bytes())?;
            self.put(&0_u64.to_le_bytes())?;
            return self.put(&0_u64.to_le_bytes());
        };
        self.put(&FLAT_TYPE_HANDLE.to_le_bytes())?;
        self.put(&0_u32.to_le_bytes())?;
        self.put(&u64::from(handle).to_le_bytes())?;
        self.put(&0_u64.to_le_bytes())
    }

    fn put(&mut self, bytes: &[u8]) -> Option<()> {
        let end = self.offset.checked_add(bytes.len())?;
        if end > self.buffer.len() {
            return None;
        }
        self.buffer[self.offset..end].copy_from_slice(bytes);
        self.offset = end;
        Some(())
    }
}

/// Writes the payload of a context-manager reply for `code` with `handle`.
/// Shared by `ServiceManager::transact` and any caller that answers a request
/// itself (local-node registration).
pub fn write_service_reply(code: u32, handle: Option<u32>, out: &mut [u8]) -> Option<usize> {
    let mut writer = ParcelWriter::new(out);
    match code {
        // Java's generated parcel for `@nullable IBinder getService` is just
        // the status and a strong binder (a null binder is a single zero
        // int32). No stability word: that belongs to the C++ parcel with an
        // offsets table.
        GET_SERVICE | CHECK_SERVICE => {
            writer.write_i32(0)?;
            writer.write_object(handle)?;
            // `Parcel::finishFlattenBinder` appends the binder's stability
            // level as an int32 after the object. A non-null remote binder is
            // system stability (0b001100); a null binder must be UNDECLARED.
            writer.write_i32(if handle.is_some() { 12 } else { 0 })?;
        }
        // The Java proxy does `readException()` then
        // `readTypedObject(Service.CREATOR)`:
        //   presence, Service.writeToParcel (union tag 0),
        //   writeTypedObject(ServiceWithMetadata) (presence),
        //   ServiceWithMetadata.writeToParcel.
        // The payload parcelable starts with a self-describing byte size
        // (`dataPosition` around writeToParcel), so the size word is
        // mandatory; without it every following read is shifted and
        // readStrongBinder reports BAD_TYPE. A missing service is still a
        // non-null `Service` whose metadata binder is null, because Java's
        // `ServiceManager.getService` dereferences `getServiceWithMetadata()`.
        GET_SERVICE2 | CHECK_SERVICE2 => {
            // The parcelable size covers the size word itself, the 24-byte
            // binder object (write_object emits a full flat_binder_object even
            // for null), the 4-byte stability word and isLazyService:
            // 4 + 24 + 4 + 4 = 36. The layout is identical for null and
            // non-null; only the object type/handle and stability differ.
            writer.write_i32(0)?; // status: no exception
            writer.write_i32(1)?; // Service is present
            writer.write_i32(0)?; // union tag: serviceWithMetadata
            writer.write_i32(1)?; // ServiceWithMetadata is present
            writer.write_i32(36)?; // parcelable payload size
            writer.write_object(handle)?; // 24-byte handle or null object
            writer.write_i32(if handle.is_some() { 12 } else { 0 })?; // stability
            writer.write_i32(0)?; // isLazyService
        }
        _ => return None,
    }
    Some(writer.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor() -> [u8; 64] {
        // "android.os.IServiceManager" as string16: length 25, units, padding.
        let text = b"android.os.IServiceManager";
        let mut out = [0_u8; 64];
        out[0..4].copy_from_slice(&(text.len() as i32).to_le_bytes());
        for (i, &b) in text.iter().enumerate() {
            out[4 + i * 2] = b;
        }
        out[4 + text.len() * 2] = 0;
        out[5 + text.len() * 2] = 0;
        out
    }

    fn add_payload(name: &str, handle: u32) -> [u8; 128] {
        let mut out = [0_u8; 128];
        let desc = descriptor();
        // 26 UTF-16 units + terminating NUL, padded to 4 bytes = 60.
        let desc_len = 4 + 26 * 2 + 2 + ((4 - (26 * 2 + 2) % 4) % 4);
        out[..desc_len].copy_from_slice(&desc[..desc_len]);
        let mut at = desc_len;
        out[at..at + 4].copy_from_slice(&(name.len() as i32).to_le_bytes());
        at += 4;
        for (i, &b) in name.as_bytes().iter().enumerate() {
            out[at + i * 2] = b;
        }
        at += name.len() * 2;
        // Terminating NUL code unit, then 4-byte alignment (`out` is zeroed).
        at += 2;
        let padding = (4 - (name.len() * 2 + 2) % 4) % 4;
        at += padding;
        out[at..at + 4].copy_from_slice(&FLAT_TYPE_HANDLE.to_le_bytes());
        out[at + 4..at + 8].copy_from_slice(&0_u32.to_le_bytes());
        out[at + 8..at + 16].copy_from_slice(&u64::from(handle).to_le_bytes());
        out[at + 16..at + 24].copy_from_slice(&0_u64.to_le_bytes());
        out
    }

    #[test]
    fn add_and_get_roundtrip() {
        let mut manager = ServiceManager::new();
        let payload = add_payload("android.echo", 7);
        assert_eq!(
            manager.transact(ADD_SERVICE, &payload, &mut [0_u8; 64]),
            Some(4)
        );

        let mut payload = [0_u8; 128];
        let desc = descriptor();
        let desc_len = 4 + 26 * 2 + 2 + ((4 - (26 * 2 + 2) % 4) % 4);
        payload[..desc_len].copy_from_slice(&desc[..desc_len]);
        let at = desc_len;
        payload[at..at + 4].copy_from_slice(&(12_i32).to_le_bytes());
        for (i, &b) in b"android.echo".iter().enumerate() {
            payload[at + 4 + i * 2] = b;
        }
        let mut reply = [0_u8; 64];
        let used = manager.transact(GET_SERVICE, &payload, &mut reply).unwrap();
        assert!(used >= 24);
        // AIDL replies start with the NO_EXCEPTION status word.
        assert_eq!(i32::from_le_bytes(reply[0..4].try_into().unwrap()), 0);
        let kind = u32::from_le_bytes(reply[4..8].try_into().unwrap());
        assert_eq!(kind, FLAT_TYPE_HANDLE);
        let handle = u64::from_le_bytes(reply[12..20].try_into().unwrap());
        assert_eq!(handle, 7);
    }

    #[test]
    fn service2_reply_is_a_union_parcelable() {
        let mut manager = ServiceManager::new();
        assert!(manager.add(Name::from_ascii(b"android.echo").unwrap(), 7));
        let mut payload = [0_u8; 128];
        let desc = descriptor();
        let desc_len = 4 + 26 * 2 + 2 + ((4 - (26 * 2 + 2) % 4) % 4);
        payload[..desc_len].copy_from_slice(&desc[..desc_len]);
        let at = desc_len;
        payload[at..at + 4].copy_from_slice(&(12_i32).to_le_bytes());
        for (i, &b) in b"android.echo".iter().enumerate() {
            payload[at + 4 + i * 2] = b;
        }
        let mut reply = [0_u8; 64];
        let used = manager.transact(GET_SERVICE2, &payload, &mut reply).unwrap();
        assert!(used >= 48);
        assert_eq!(i32::from_le_bytes(reply[0..4].try_into().unwrap()), 0);
        // Service presence, union tag 0, variant presence, variant size.
        assert_eq!(i32::from_le_bytes(reply[4..8].try_into().unwrap()), 1);
        assert_eq!(i32::from_le_bytes(reply[8..12].try_into().unwrap()), 0);
        assert_eq!(i32::from_le_bytes(reply[12..16].try_into().unwrap()), 1);
        assert_eq!(i32::from_le_bytes(reply[16..20].try_into().unwrap()), 36);
        assert_eq!(u32::from_le_bytes(reply[20..24].try_into().unwrap()), FLAT_TYPE_HANDLE);
        assert_eq!(u64::from_le_bytes(reply[28..36].try_into().unwrap()), 7);
        assert_eq!(i32::from_le_bytes(reply[44..48].try_into().unwrap()), 12);
        assert_eq!(i32::from_le_bytes(reply[48..52].try_into().unwrap()), 0);
    }

    #[test]
    fn unknown_service_is_a_null_object() {
        let mut manager = ServiceManager::new();
        let mut payload = [0_u8; 128];
        let desc = descriptor();
        let desc_len = 4 + 26 * 2 + 2 + ((4 - (26 * 2 + 2) % 4) % 4);
        payload[..desc_len].copy_from_slice(&desc[..desc_len]);
        let at = desc_len;
        payload[at..at + 4].copy_from_slice(&(7_i32).to_le_bytes());
        for (i, &b) in b"missing".iter().enumerate() {
            payload[at + 4 + i * 2] = b;
        }
        let mut reply = [0_u8; 64];
        let used = manager
            .transact(GET_SERVICE, &payload, &mut reply)
            .expect("null object is still a reply");
        assert!(used >= 28);
        assert_eq!(i32::from_le_bytes(reply[0..4].try_into().unwrap()), 0);
        // A null strong binder is a full flat_binder_object with type BINDER
        // and zero binder/cookie; libbinder consumes 24 bytes for it.
        assert_eq!(u32::from_le_bytes(reply[4..8].try_into().unwrap()), FLAT_TYPE_BINDER);
        assert_eq!(u64::from_le_bytes(reply[12..20].try_into().unwrap()), 0);
        assert_eq!(u64::from_le_bytes(reply[20..28].try_into().unwrap()), 0);
        assert_eq!(i32::from_le_bytes(reply[28..32].try_into().unwrap()), 0);
    }

    #[test]
    fn list_reports_registered_names() {
        let mut manager = ServiceManager::new();
        assert!(manager.add(Name::from_ascii(b"svc.one").unwrap(), 3));
        assert!(manager.add(Name::from_ascii(b"svc.two").unwrap(), 4));
        let mut payload = [0_u8; 64];
        let desc = descriptor();
        payload[..4 + 25 * 2 + 2].copy_from_slice(&desc[..4 + 25 * 2 + 2]);
        let mut reply = [0_u8; 256];
        let used = manager
            .transact(LIST_SERVICES, &payload, &mut reply)
            .unwrap();
        assert!(used > 8);
        let count = i32::from_le_bytes(reply[4..8].try_into().unwrap());
        assert_eq!(count, 2);
    }
}
