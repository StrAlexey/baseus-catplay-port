//! CATPLAY: enter FEL (USB recovery) when the dongle's button is held at boot.
//!
//! The physical button is an ADC key on the sun20i-d1-style GPADC (@0x02009000),
//! not a GPIO. Released it reads full-scale (~4095 / 1800 mV); pressed it pulls the
//! channel to ground (~0). We read channel 0 from userspace via /dev/mem.
//!
//! When held, we arm the SPL FEL flag and trigger a watchdog reset, exactly like the
//! SPL `sunxi_fel_recover()` path (RTC flag 0x5aa5a55a @0x07090108 + WDT @0x020500a0):
//! the SPL checks that flag on the next boot (patches 0035/0036) and jumps to BROM FEL.
//! This matches the stock dongle, where the button entered FEL for reflashing.
//!
//! Verified live (telnet debug build): released ch0 = 4095, pressed ch0 = 0; and the
//! same RTC+WDT sequence (tool `felset`) dropped the unit to FEL without shorting.

use core::time::Duration;

use crate::{SystemUtil, dmesg};

const CCU_BASE: libc::off_t = 0x0200_1000; // clock controller
const GPADC_BASE: libc::off_t = 0x0200_9000; // general-purpose ADC
const RTC_BASE: libc::off_t = 0x0709_0000; // RTC (holds the FEL flag)
const WDT_BASE: libc::off_t = 0x0205_0000; // watchdog

const PAGE: usize = 0x1000;

// GPADC register offsets (sun20i-d1 IP), in 32-bit words.
const GP_CTRL: usize = 0x04 / 4;
const GP_CS_EN: usize = 0x08 / 4;
const GP_DATA_INTS: usize = 0x38 / 4;
const GP_CH0_DATA: usize = 0x80 / 4;

// CCU GPADC bus gate + reset share one register at 0x9EC.
const CCU_GPADC_BGR: usize = 0x9EC / 4;

// FEL flag register inside the RTC page, and its magic value (must match SPL fel.h).
const RTC_FEL_OFF: usize = 0x108 / 4;
const FEL_MAGIC: u32 = 0x5aa5_a55a;

// Watchdog registers relative to base 0x0a0 (sun20i): +0x10 ctrl, +0x14 cfg, +0x18 mode.
const WDT_REG: usize = 0x0a0 / 4;

const SAMPLES: u32 = 10;
const PRESSED_RAW_MAX: u32 = 0x400; // pressed reads ~0; well below this (~450 mV)
const RELEASED_RAW_MIN: u32 = 0xC00; // released reads ~4095; above this (~1350 mV)

pub struct FelButton;

impl FelButton {
    /// If the button is held at boot, drop to FEL (never returns). Otherwise return.
    /// Fails safe: any mmap/open problem, or an ADC that is not clearly converting,
    /// leaves the normal boot untouched.
    pub fn check_and_maybe_fel() {
        unsafe {
            let fd = libc::open(b"/dev/mem\0".as_ptr().cast(), libc::O_RDWR);
            if fd < 0 {
                dmesg!("<4>[felbtn] WARN: cannot open /dev/mem");
                return;
            }
            if Self::button_pressed(fd) {
                dmesg!("[felbtn] Button held at boot -> entering FEL");
                Self::enter_fel(fd); // never returns on success
                dmesg!("<4>[felbtn] WARN: FEL trigger returned");
            }
            libc::close(fd);
        }
    }

    unsafe fn map(fd: libc::c_int, base: libc::off_t) -> *mut u32 {
        let p = unsafe {
            libc::mmap(
                core::ptr::null_mut(),
                PAGE,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                base,
            )
        };
        if p == libc::MAP_FAILED {
            core::ptr::null_mut()
        } else {
            p.cast()
        }
    }

    unsafe fn button_pressed(fd: libc::c_int) -> bool {
        let ccu = unsafe { Self::map(fd, CCU_BASE) };
        let gp = unsafe { Self::map(fd, GPADC_BASE) };
        if ccu.is_null() || gp.is_null() {
            if !ccu.is_null() {
                unsafe { libc::munmap(ccu.cast(), PAGE) };
            }
            if !gp.is_null() {
                unsafe { libc::munmap(gp.cast(), PAGE) };
            }
            return false;
        }

        unsafe {
            // Power on the GPADC: de-assert reset (BIT16), then add bus gate (BIT0).
            core::ptr::write_volatile(ccu.add(CCU_GPADC_BGR), 0x0001_0000);
            SystemUtil::sleep(Duration::from_millis(1));
            core::ptr::write_volatile(ccu.add(CCU_GPADC_BGR), 0x0001_0001);
            SystemUtil::sleep(Duration::from_millis(1));

            // CTRL: autocali on + continuous work mode; enable channel 0; set adc_en.
            core::ptr::write_volatile(gp.add(GP_CTRL), 0x0088_0000);
            core::ptr::write_volatile(gp.add(GP_CS_EN), 0x0000_0001);
            core::ptr::write_volatile(gp.add(GP_CTRL), 0x0089_0000);
            // Clear any stale data-ready status, then let it settle.
            core::ptr::write_volatile(gp.add(GP_DATA_INTS), 0xFFFF_FFFF);
            SystemUtil::sleep(Duration::from_millis(30));

            let mut low = 0u32;
            let mut high = 0u32;
            let mut converted = 0u32;
            for _ in 0..SAMPLES {
                let ints = core::ptr::read_volatile(gp.add(GP_DATA_INTS));
                if ints & 0x1 != 0 {
                    converted += 1;
                    core::ptr::write_volatile(gp.add(GP_DATA_INTS), 0x1); // ack
                }
                let raw = core::ptr::read_volatile(gp.add(GP_CH0_DATA)) & 0xFFF;
                if raw < PRESSED_RAW_MAX {
                    low += 1;
                }
                if raw > RELEASED_RAW_MIN {
                    high += 1;
                }
                SystemUtil::sleep(Duration::from_millis(10));
            }

            libc::munmap(ccu.cast(), PAGE);
            libc::munmap(gp.cast(), PAGE);

            // Pressed iff the ADC is clearly converting (not dead/ungated), never read
            // high (so the button really is down), and read low on every sample.
            converted >= 1 && high == 0 && low >= SAMPLES
        }
    }

    /// Arm the SPL FEL flag and trigger an immediate watchdog reset. Never returns.
    unsafe fn enter_fel(fd: libc::c_int) {
        let rtc = unsafe { Self::map(fd, RTC_BASE) };
        let wdt = unsafe { Self::map(fd, WDT_BASE) };
        if rtc.is_null() || wdt.is_null() {
            return;
        }
        unsafe {
            core::ptr::write_volatile(rtc.add(RTC_FEL_OFF), FEL_MAGIC);
            let _ = core::ptr::read_volatile(rtc.add(RTC_FEL_OFF)); // readback barrier

            let mut v = core::ptr::read_volatile(wdt.add(WDT_REG + 5)); // +0x14 cfg
            v = (v & !0x3) | 0x16aa_0001;
            core::ptr::write_volatile(wdt.add(WDT_REG + 5), v);
            let mut v = core::ptr::read_volatile(wdt.add(WDT_REG + 6)); // +0x18 mode
            v = (v & !(0xf << 4)) | 0x16aa_0001;
            core::ptr::write_volatile(wdt.add(WDT_REG + 6), v);
            core::ptr::write_volatile(wdt.add(WDT_REG + 4), (0x0a57 << 1) | 1); // +0x10 restart

            loop {
                core::hint::spin_loop();
            }
        }
    }
}
