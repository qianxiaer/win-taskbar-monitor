#![cfg_attr(not(test), windows_subsystem = "windows")]

mod config;
mod metrics;
mod renderer;
mod taskbar;
mod window;

use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mutex = CreateMutexW(
            None,
            false,
            w!("Local\\WinTaskbarMonitor_SingleInstance_Mutex"),
        );
        if let Ok(handle) = mutex {
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return;
            }
            let mut cfg = config::load_config();
            config::ensure_autostart_on_boot(&mut cfg);
            let _ = window::run_app(cfg);
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::metrics::MetricsCollector;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn test_metrics_collection() {
        let mut collector = MetricsCollector::new();
        let _ = collector.sample_once();
        thread::sleep(Duration::from_millis(250));
        let snap = collector.sample_once();

        println!("Sampled metrics: {:?}", snap);
        assert!(snap.mem_total_gb > 1.0, "Total RAM should be > 1 GB");
        assert!(snap.mem_usage > 0.0 && snap.mem_usage <= 100.0);
        assert!(snap.cpu_usage >= 0.0 && snap.cpu_usage <= 100.0);
        assert!(
            snap.cpu_temp.is_some(),
            "CPU/ThermalZone temperature should be readable on this machine"
        );
        assert!(
            snap.gpu_usage.is_some() && snap.gpu_temp.is_some(),
            "NVIDIA GPU metrics via NVML should be available on this machine"
        );
        assert!(snap.net_up_bps.is_finite() && snap.net_up_bps >= 0.0);
        assert!(snap.net_down_bps.is_finite() && snap.net_down_bps >= 0.0);
    }
}
