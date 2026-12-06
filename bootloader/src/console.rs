//! Early console: PL011 (QEMU/RPi) and Qualcomm GENI (phones/tablets).
//!
//! MMU is off at this point, so every address is used as a physical address.

#![allow(dead_code)]

use crate::fdt::Uart;

fn rd32(a: usize) -> u32 {
    unsafe { core::ptr::read_volatile(a as *const u32) }
}
fn wr32(a: usize, v: u32) {
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}
fn rd8(a: usize) -> u8 {
    unsafe { core::ptr::read_volatile(a as *const u8) }
}
fn wr8(a: usize, v: u8) {
    unsafe { core::ptr::write_volatile(a as *mut u8, v) }
}

// PL011
const PL011_DR: usize = 0x00;
const PL011_FR: usize = 0x18;
const PL011_TXFF: u32 = 1 << 5;
const PL011_RXFE: u32 = 1 << 4;

// GENI SE (same offsets as the kernel driver / Linux geni-se.h)
const SE_GENI_STATUS: usize = 0x40;
const SE_GENI_DMA_MODE_EN: usize = 0x258;
const SE_GENI_BYTE_GRAN: usize = 0x254;
const SE_GENI_TX_PACKING_CFG0: usize = 0x260;
const SE_GENI_TX_PACKING_CFG1: usize = 0x264;
const SE_UART_TX_WORD_LEN: usize = 0x268;
const SE_UART_TX_STOP_BIT_LEN: usize = 0x26c;
const SE_UART_TX_TRANS_LEN: usize = 0x270;
const SE_UART_TX_TRANS_CFG: usize = 0x25c;
const SE_UART_TX_PARITY_CFG: usize = 0x2a4;
const SE_GENI_M_CMD0: usize = 0x600;
const SE_GENI_M_IRQ_STATUS: usize = 0x610;
const SE_GENI_M_IRQ_CLEAR: usize = 0x618;
const SE_GENI_TX_FIFON: usize = 0x700;
const SE_GENI_TX_WATERMARK_REG: usize = 0x80c;
const M_OPCODE_SHFT: u32 = 27;
const UART_START_TX: u32 = 0x1;
const M_TX_FIFO_WATERMARK_EN: u32 = 1 << 30;
const M_CMD_DONE_EN: u32 = 1 << 0;
const GENI_DMA_MODE_EN: u32 = 1 << 0;
const UART_CTS_MASK: u32 = 1 << 1;
const PACKING_CFG0: u32 = 0;
const PACKING_CFG1: u32 = 0;

pub enum Console {
    None,
    Pl011(usize),
    Geni(usize),
}

impl Console {
    pub fn init(uart: Option<Uart>) -> Self {
        match uart {
            Some(Uart { base, geni: false }) => Console::Pl011(base as usize),
            Some(Uart { base, geni: true }) => {
                let b = base as usize;
                // FIFO mode, 8n1, 4 bytes per FIFO word.
                wr32(b + SE_GENI_M_IRQ_CLEAR, 0xffff_ffff);
                let dma = rd32(b + SE_GENI_DMA_MODE_EN) & !GENI_DMA_MODE_EN;
                wr32(b + SE_GENI_DMA_MODE_EN, dma);
                wr32(b + SE_GENI_TX_PACKING_CFG0, PACKING_CFG0);
                wr32(b + SE_GENI_TX_PACKING_CFG1, PACKING_CFG1);
                wr32(b + SE_GENI_BYTE_GRAN, 0);
                wr32(b + SE_UART_TX_WORD_LEN, 8);
                wr32(b + SE_UART_TX_STOP_BIT_LEN, 0);
                wr32(b + SE_UART_TX_TRANS_CFG, UART_CTS_MASK);
                wr32(b + SE_UART_TX_PARITY_CFG, 0);
                wr32(b + SE_GENI_TX_WATERMARK_REG, 1);
                Console::Geni(b)
            }
            None => Console::None,
        }
    }

    pub fn puts(&mut self, s: &str) {
        for b in s.bytes() {
            self.putc(b);
        }
    }

    pub fn putc(&mut self, c: u8) {
        match *self {
            Console::Pl011(b) => {
                let mut spins = 0u32;
                while rd32(b + PL011_FR) & PL011_TXFF != 0 && spins < 1_000_000 {
                    spins += 1;
                }
                wr8(b + PL011_DR, c);
            }
            Console::Geni(b) => geni_putc(b, c),
            Console::None => {}
        }
    }

    pub fn getc(&mut self) -> Option<u8> {
        match *self {
            Console::Pl011(b) => {
                if rd32(b + PL011_FR) & PL011_RXFE != 0 {
                    None
                } else {
                    Some(rd8(b + PL011_DR))
                }
            }
            _ => None,
        }
    }

    pub fn hex(&mut self, v: u64) {
        self.puts("0x");
        for i in (0..16).rev() {
            let d = ((v >> (i * 4)) & 0xf) as u8;
            self.putc(if d < 10 { b'0' + d } else { b'a' + d - 10 });
        }
    }
}

fn geni_putc(base: usize, byte: u8) {
    wr32(base + SE_UART_TX_TRANS_LEN, 1);
    wr32(base + SE_GENI_M_CMD0, UART_START_TX << M_OPCODE_SHFT);
    if !poll(base + SE_GENI_M_IRQ_STATUS, M_TX_FIFO_WATERMARK_EN) {
        return;
    }
    wr32(base + SE_GENI_TX_FIFON, byte as u32);
    wr32(base + SE_GENI_M_IRQ_CLEAR, M_TX_FIFO_WATERMARK_EN);
    if !poll(base + SE_GENI_M_IRQ_STATUS, M_CMD_DONE_EN) {
        return;
    }
    wr32(base + SE_GENI_M_IRQ_CLEAR, M_CMD_DONE_EN);
    let _ = SE_GENI_STATUS;
}

fn poll(reg: usize, bit: u32) -> bool {
    let mut spins = 0u32;
    while rd32(reg) & bit == 0 {
        spins += 1;
        if spins > 2_000_000 {
            return false;
        }
    }
    true
}
