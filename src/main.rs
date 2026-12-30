#![cfg_attr(not(test), windows_subsystem = "windows")]

#[cfg(windows)]
mod config;
#[cfg(windows)]
mod flyout;
#[cfg(windows)]
mod metrics;
#[cfg(windows)]
mod renderer;
#[cfg(windows)]
mod taskbar;
mod update_logic;
#[cfg(windows)]
mod updater;
#[cfg(windows)]
mod window;

#[cfg(not(windows))]
fn main() {
    eprintln!("win-taskbar-monitor 仅支持 Windows；非 Windows 平台仅用于跑 update_logic 单测。");
}

#[cfg(windows)]
use windows::core::w;
#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
#[cfg(windows)]
use windows::Win32::System::Threading::CreateMutexW;
#[cfg(windows)]
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

#[cfg(windows)]
fn main() {
    // 热替换更新后新进程带 --wait-pid 启动：先等旧进程退出，
    // 否则单实例互斥锁会把新进程挡回去。
    if let Some(pid) = update_logic::parse_wait_pid(std::env::args()) {
        if pid != std::process::id() {
            updater::wait_for_pid(pid);
        }
    }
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
            // 清理上次更新残留的 .old 备份与临时下载文件
            updater::cleanup_leftovers();
            let mut cfg = config::load_config();
            config::ensure_autostart_on_boot(&mut cfg);
            let _ = window::run_app(cfg);
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(all(test, windows))]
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
