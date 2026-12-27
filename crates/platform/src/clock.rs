//! Suspend-aware clock for authorization and input deadlines.
pub fn millis() -> u64 {
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn GetTickCount64() -> u64;
        }
        // SAFETY: GetTickCount64 has no arguments and returns a system-owned counter.
        return unsafe { GetTickCount64() };
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let mut value = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: clock_gettime writes exactly one valid timespec.
        if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut value) } == 0 {
            return value.tv_sec as u64 * 1000 + value.tv_nsec as u64 / 1_000_000;
        }
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        #[repr(C)]
        struct Timebase {
            numer: u32,
            denom: u32,
        }
        unsafe extern "C" {
            fn mach_continuous_time() -> u64;
            fn mach_timebase_info(value: *mut Timebase) -> i32;
        }
        let mut base = Timebase { numer: 0, denom: 0 };
        if unsafe { mach_timebase_info(&mut base) } == 0 && base.denom != 0 {
            return ((unsafe { mach_continuous_time() } as u128) * base.numer as u128
                / base.denom as u128
                / 1_000_000) as u64;
        }
    }
    #[cfg(not(windows))]
    {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_millis() as u64
    }
}
