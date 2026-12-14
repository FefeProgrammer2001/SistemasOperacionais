use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::zip::Entry;

pub fn mtime(e: &Entry) -> SystemTime {
    let secs = e.mtime_unix.unwrap_or_else(|| dos_to_unix(e.dos_date, e.dos_time));
    if secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(secs as u64)
    } else {
        UNIX_EPOCH - Duration::from_secs(secs.unsigned_abs())
    }
}

fn campos(date: u16, time: u16) -> (i32, i32, i32, i32, i32, i32) {
    (
        (date >> 9) as i32 + 1980,
        ((date >> 5) & 0xf) as i32,
        (date & 0x1f) as i32,
        (time >> 11) as i32,
        ((time >> 5) & 0x3f) as i32,
        ((time & 0x1f) * 2) as i32,
    )
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod libc_tm {
    use std::os::raw::{c_char, c_int, c_long};
    
    #[repr(C)]
    pub struct Tm {
        pub tm_sec: c_int,
        pub tm_min: c_int,
        pub tm_hour: c_int,
        pub tm_mday: c_int,
        pub tm_mon: c_int,
        pub tm_year: c_int,
        pub tm_wday: c_int,
        pub tm_yday: c_int,
        pub tm_isdst: c_int,
        pub tm_gmtoff: c_long,
        pub tm_zone: *const c_char,
    }

    unsafe extern "C" {
        pub fn mktime(tm: *mut Tm) -> c_long;
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn dos_to_unix(date: u16, time: u16) -> i64 {
    use std::mem::MaybeUninit;
    use std::ptr;

    let (y, mo, d, h, mi, s) = campos(date, time);
    let mut tm = MaybeUninit::<libc_tm::Tm>::uninit();
    unsafe {
        ptr::write_bytes(tm.as_mut_ptr(), 0, 1);
        let t = &mut *tm.as_mut_ptr();
        t.tm_year = y - 1900;
        t.tm_mon = mo - 1;
        t.tm_mday = d;
        t.tm_hour = h;
        t.tm_min = mi;
        t.tm_sec = s;
        t.tm_isdst = -1;
        libc_tm::mktime(t) as i64
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn dos_to_unix(date: u16, time: u16) -> i64 {
    let (y, mo, d, h, mi, s) = campos(date, time);
    let y = if mo <= 2 { y - 1 } else { y } as i64;
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days * 86400 + h as i64 * 3600 + mi as i64 * 60 + s as i64
}