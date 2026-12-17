#![no_std]
#![no_main]

#[path = "../ipc.rs"]
mod ipc;
#[path = "../syscall.rs"]
mod syscall;

use core::panic::PanicInfo;

const SYS_HOST_DISPLAY_MAP: u64 = 130;
const CMD_OFF: u64 = 0x90000;
const CMD_DATA: u64 = 0x90010;
const CMD_SLOTS: u32 = 16;
const CMD_SLOT_BYTES: u64 = 64;
const AUDIO_OFF: u64 = 0xA0000;
const AUDIO_DATA: u64 = 0xA0010;
const AUDIO_CAP: u64 = 32768;
const OP_TOAST: u32 = 1;
const OP_CLIPBOARD: u32 = 2;
const OP_NOTIFY: u32 = 3;
const OP_TONE: u32 = 4;
const OP_VIBRATE: u32 = 5;
const OP_INTENT: u32 = 6;

unsafe fn host_display_map() -> u64 {
    let result: u64;
    core::arch::asm!(
        "svc #0",
        in("x8") SYS_HOST_DISPLAY_MAP,
        inlateout("x0") 0u64 => result,
        options(nostack),
    );
    result
}

fn queue(base: u64, op: u32, message: &str) -> bool {
    unsafe {
        let head = core::ptr::read_volatile((base + CMD_OFF) as *const u32) as u64;
        let tail = core::ptr::read_volatile((base + CMD_OFF + 4) as *const u32) as u64;
        let next = (head + 1) % (CMD_SLOTS as u64);
        if next == tail {
            return false;
        }
        let slot = base + CMD_DATA + head * CMD_SLOT_BYTES;
        let bytes = message.as_bytes();
        let len = bytes.len().min(48);
        core::ptr::write_volatile(slot as *mut u32, op);
        core::ptr::write_volatile((slot + 4) as *mut u32, len as u32);
        for (i, &b) in bytes[..len].iter().enumerate() {
            core::ptr::write_volatile((slot + 8 + i as u64) as *mut u8, b);
        }
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
        core::ptr::write_volatile((base + CMD_OFF) as *mut u32, next as u32);
        true
    }
}

#[no_mangle]
#[link_section = ".text._start"]
pub extern "C" fn _start(_argument: u64) -> ! {
    let base = unsafe { host_display_map() };
    if base == 0 || base == u64::MAX || base == !0u64 {
        syscall::print("aospcmd: host display device unavailable\r\n");
        syscall::exit();
    }
    let a = queue(base, OP_TOAST, "Hello from Silver guest via crDroid host Toast");
    let b = queue(base, OP_CLIPBOARD, "SilverAPK clipboard: guest -> crDroid host bridge works");
    let c = queue(base, OP_NOTIFY, "crDroid GSI host bridge: guest Silver task is alive");
    let d = queue(base, OP_TONE, "tone");
    let e = queue(base, OP_VIBRATE, "vibrate");
    let f = queue(base, OP_INTENT, "android.settings.SETTINGS");
    syscall::print("aospcmd: queued toast=");
    syscall::print_dec_u64(a as u64);
    syscall::print(" clipboard=");
    syscall::print_dec_u64(b as u64);
    syscall::print(" notify=");
    syscall::print_dec_u64(c as u64);
    syscall::print(" tone=");
    syscall::print_dec_u64(d as u64);
    syscall::print(" vibrate=");
    syscall::print_dec_u64(e as u64);
    syscall::print(" intent=");
    syscall::print_dec_u64(f as u64);
    syscall::print("\r\n");
    // Queue a short 440 Hz mono PCM_16 square wave (0.25 s at 44100 Hz) on
    // the shared audio ring for the APK AudioTrack host device.
    let samples: u32 = 11025;
    unsafe {
        for i in 0..samples {
            let value: i16 = if (i / 50) % 2 == 0 { 12000 } else { -12000 };
            let pos = ((i as u64) * 2) % AUDIO_CAP;
            let bytes = value.to_le_bytes();
            core::ptr::write_volatile((base + AUDIO_DATA + pos) as *mut u8, bytes[0]);
            core::ptr::write_volatile((base + AUDIO_DATA + pos + 1) as *mut u8, bytes[1]);
        }
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
        let write = core::ptr::read_volatile((base + AUDIO_OFF) as *const u32);
        core::ptr::write_volatile((base + AUDIO_OFF) as *mut u32, write.wrapping_add(samples * 2));
    }
    syscall::print("aospcmd: queued pcm bytes=");
    syscall::print_dec_u64((samples * 2) as u64);
    syscall::print("\r\n");
    syscall::exit();
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("wfe", options(nomem, nostack)) };
    }
}
