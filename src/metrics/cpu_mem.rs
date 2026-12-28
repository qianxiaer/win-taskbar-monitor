use std::mem::size_of;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Default)]
pub struct CpuSampler {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    initialized: bool,
}

#[inline]
fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

impl CpuSampler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sample_usage(&mut self) -> f32 {
        let mut idle = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();

        let ok = unsafe {
            GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_ok()
        };
        if !ok {
            return 0.0;
        }

        let idle_ticks = filetime_to_u64(idle);
        let kernel_ticks = filetime_to_u64(kernel);
        let user_ticks = filetime_to_u64(user);

        if !self.initialized {
            self.prev_idle = idle_ticks;
            self.prev_kernel = kernel_ticks;
            self.prev_user = user_ticks;
            self.initialized = true;
            return 0.0;
        }

        let idle_delta = idle_ticks.saturating_sub(self.prev_idle);
        let kernel_delta = kernel_ticks.saturating_sub(self.prev_kernel);
        let user_delta = user_ticks.saturating_sub(self.prev_user);

        self.prev_idle = idle_ticks;
        self.prev_kernel = kernel_ticks;
        self.prev_user = user_ticks;

        // GetSystemTimes' kernel time includes idle time
        let total = kernel_delta.saturating_add(user_delta);
        if total == 0 {
            return 0.0;
        }
        let busy = total.saturating_sub(idle_delta);
        ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
    }
}

pub fn sample_memory() -> (f32, f32, f32) {
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut mem).is_ok() };
    if !ok || mem.ullTotalPhys == 0 {
        return (0.0, 0.0, 0.0);
    }

    let total_bytes = mem.ullTotalPhys as f64;
    let avail_bytes = mem.ullAvailPhys as f64;
    let used_bytes = (total_bytes - avail_bytes).max(0.0);
    let gib = 1024.0 * 1024.0 * 1024.0;
    let total_gb = (total_bytes / gib) as f32;
    let used_gb = (used_bytes / gib) as f32;
    let usage_pct = ((used_bytes / total_bytes) * 100.0).clamp(0.0, 100.0) as f32;
    (usage_pct, used_gb, total_gb)
}
