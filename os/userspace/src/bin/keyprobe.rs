#![no_std]
#![no_main]

#[path = "../ipc.rs"]
mod ipc;
#[path = "../syscall.rs"]
mod syscall;

use core::panic::PanicInfo;

const SYS_HOST_DISPLAY_MAP: u64 = 130;
const KEY_OFF: u64 = 0xB0000;
const KEY_DATA: u64 = 0xB0010;
const KEY_SLOTS: u32 = 64;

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

#[no_mangle]
#[link_section = ".text._start"]
pub extern "C" fn _start(_argument: u64) -> ! {
    let base = unsafe { host_display_map() };
    if base == 0 || base == u64::MAX || base == !0u64 {
        syscall::print("keyprobe: host display device unavailable\r\n");
        syscall::exit();
    }
    syscall::print("keyprobe: waiting for Android key events\r\n");
    let mut count = 0u64;
    for _tick in 0..400u32 {
        unsafe {
            let head = core::ptr::read_volatile((base + KEY_OFF) as *const u32);
            let mut tail = core::ptr::read_volatile((base + KEY_OFF + 4) as *const u32);
            while tail != head {
                let off = KEY_DATA + (tail as u64) * 8;
                let code = core::ptr::read_volatile((base + off) as *const u32);
                let action = core::ptr::read_volatile((base + off + 4) as *const u32);
                syscall::print("keyprobe: key code=");
                syscall::print_dec_u64(code as u64);
                syscall::print(" action=");
                syscall::print_dec_u64(action as u64);
                syscall::print("\r\n");
                count += 1;
                tail = (tail + 1) % KEY_SLOTS;
                core::ptr::write_volatile((base + KEY_OFF + 4) as *mut u32, tail);
            }
        }
        syscall::sleep(20);
    }
    syscall::print("keyprobe: done keys=");
    syscall::print_dec_u64(count);
    syscall::print("\r\n");
    syscall::exit();
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("wfe", options(nomem, nostack)) };
    }
}
