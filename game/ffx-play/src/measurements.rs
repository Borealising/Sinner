//! Processor and memory used by the game, for the in-game display and the log.
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Measurements { depart: Option<(Instant, Duration)>, pub cpu: f64, pub ram: u64, /** Graphics card, in %; `None`: the system does not say. */ pub gpu: Option<u32> }

impl Measurements {
    /// To call twice per second. `cpu`: share of all the cores, in %; `ram`: resident MB.
    pub fn refresh(&mut self) {
        self.gpu = crate::gpu::occupation();
        let (now_value, Some((cpu, ram))) = (Instant::now(), processus()) else { return };
        if let Some((t, before_value)) = self.depart {
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
            let duration = now_value.duration_since(t).as_secs_f64();
            if duration > 0.0 { self.cpu = (cpu.saturating_sub(before_value).as_secs_f64() / duration / cores * 100.0).min(100.0); }
        }
        self.depart = Some((now_value, cpu));
        self.ram = ram >> 20;
    }
}

/// Total computing time and resident bytes.
#[cfg(target_vendor = "apple")]
fn processus() -> Option<(Duration, u64)> {
    // SAFETY: the kernel writes to local structures with sizes specified by libc.
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        let mut info: libc::mach_task_basic_info_data_t = std::mem::zeroed();
        let mut count = libc::MACH_TASK_BASIC_INFO_COUNT;
        if libc::getrusage(libc::RUSAGE_SELF, &mut usage) != 0 ||
            libc::task_info(libc::mach_task_self(), libc::MACH_TASK_BASIC_INFO,
                std::ptr::addr_of_mut!(info).cast(), &mut count) != libc::KERN_SUCCESS { return None; }
        let elapsed = |t: libc::timeval| Duration::new(t.tv_sec as u64, t.tv_usec as u32 * 1000);
        Some((elapsed(usage.ru_utime) + elapsed(usage.ru_stime), info.resident_size))
    }
}

#[cfg(not(any(windows, target_vendor = "apple")))]
fn processus() -> Option<(Duration, u64)> {
    let state_value = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The program name, in parentheses, may contain spaces.
    let fields: Vec<u64> = state_value.rsplit(')').next()?.split_whitespace().skip(1).map(|v| v.parse().unwrap_or(0)).collect();
    // utime, stime in hundredths of a second (USER_HZ); memory in `status`, without assuming the size of a page.
    let time_value = Duration::from_millis(10 * (fields.get(10)? + fields.get(11)?));
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let ko: u64 = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?.split_whitespace().next()?.parse().ok()?;
    Some((time_value, ko << 10))
}

#[cfg(windows)]
fn processus() -> Option<(Duration, u64)> {
    #[repr(C)]
    #[derive(Default)]
    struct Memory { size_value: u32, defaults: u32, pointe: usize, resident: usize, rest: [usize; 6] }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessTimes(p: isize, start_data: *mut u64, end_value: *mut u64, kernel: *mut u64, program_value: *mut u64) -> i32;
        fn K32GetProcessMemoryInfo(p: isize, m: *mut Memory, size_value: u32) -> i32;
    }
    let (mut t, mut m) = ([0u64; 4], Memory { size_value: std::mem::size_of::<Memory>() as u32, ..Default::default() });
    // SAFETY: local buffers of the size expected by these functions.
    unsafe {
        let p = GetCurrentProcess();
        let [a, b, c, d] = &mut t;
        if GetProcessTimes(p, a, b, c, d) == 0 || K32GetProcessMemoryInfo(p, &mut m, m.size_value) == 0 { return None; }
    }
    Some((Duration::from_nanos(100 * (t[2] + t[3])), m.resident as u64))
}

#[cfg(test)]
mod tests {
    #[test]
    fn processus_readable() {
        let (_, ram) = super::processus().unwrap();
        assert!(ram > 1 << 20);
    }
}
