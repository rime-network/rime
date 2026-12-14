//! Process memory measurement for the node's `--max-memory` guard.
//! The T0 node keeps the whole chain in memory, so a long or spammed chain must stop the node
//! cleanly before the operating system kills it.

/// Resident memory in bytes: current on Linux, the peak so far on macOS, unavailable elsewhere.
pub fn resident() -> Option<u64> {
    imp::resident()
}

#[cfg(target_os = "linux")]
mod imp {
    pub fn resident() -> Option<u64> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
        let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kib * 1024)
    }
}

#[cfg(target_os = "macos")]
mod imp {
    #[repr(C)]
    struct Rusage {
        utime: [i64; 2],
        stime: [i64; 2],
        maxrss: i64,
        rest: [i64; 13],
    }

    unsafe extern "C" {
        fn getrusage(who: i32, usage: *mut Rusage) -> i32;
    }

    pub fn resident() -> Option<u64> {
        let mut u = Rusage { utime: [0; 2], stime: [0; 2], maxrss: 0, rest: [0; 13] };
        // SAFETY: `u` matches the 64-bit `struct rusage` layout, and getrusage only writes into it.
        let ok = unsafe { getrusage(0, &mut u) } == 0;
        // macOS reports ru_maxrss in bytes.
        ok.then_some(u.maxrss as u64)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod imp {
    pub fn resident() -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn measures_this_process() {
        let r = super::resident().unwrap();
        assert!(r > 1 << 20 && r < 1 << 40, "{r}");
    }
}
