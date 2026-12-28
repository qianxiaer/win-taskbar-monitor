pub mod cpu_mem;
pub mod gpu;
pub mod network;
pub mod thermal;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use self::cpu_mem::{CpuSampler, sample_memory};
use self::gpu::GpuSampler;
use self::network::NetworkSampler;
use self::thermal::ThermalSampler;

#[derive(Debug, Clone, Default)]
pub struct MetricsSnapshot {
    pub cpu_usage: f32,
    pub cpu_temp: Option<f32>,
    pub mem_usage: f32,
    pub mem_used_gb: f32,
    pub mem_total_gb: f32,
    pub gpu_usage: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub gpu_vram_used_gb: Option<f32>,
    pub gpu_vram_total_gb: Option<f32>,
    pub gpu_name: Option<String>,
    pub thermal_source: &'static str,
    pub net_up_bps: f64,
    pub net_down_bps: f64,
}

pub struct MetricsCollector {
    cpu: CpuSampler,
    gpu: GpuSampler,
    network: NetworkSampler,
    thermal: ThermalSampler,
}

impl MetricsCollector {
    pub fn new() -> Self {
        Self {
            cpu: CpuSampler::new(),
            gpu: GpuSampler::new(),
            network: NetworkSampler::new(),
            thermal: ThermalSampler::new(),
        }
    }

    pub fn sample_once(&mut self) -> MetricsSnapshot {
        let cpu_usage = self.cpu.sample_usage();
        let (mem_usage, mem_used_gb, mem_total_gb) = sample_memory();
        let gpu_sample = self.gpu.sample();
        let (net_up_bps, net_down_bps) = self.network.sample();
        let (cpu_temp, thermal_source) = self.thermal.sample();

        MetricsSnapshot {
            cpu_usage,
            cpu_temp,
            mem_usage,
            mem_used_gb,
            mem_total_gb,
            gpu_usage: gpu_sample.usage,
            gpu_temp: gpu_sample.temp,
            gpu_vram_used_gb: gpu_sample.vram_used_gb,
            gpu_vram_total_gb: gpu_sample.vram_total_gb,
            gpu_name: gpu_sample.name,
            thermal_source,
            net_up_bps,
            net_down_bps,
        }
    }
}

pub fn start_metrics_thread(
    shared: Arc<RwLock<MetricsSnapshot>>,
    refresh_ms: Arc<AtomicU64>,
    hwnd_raw: isize,
    msg_id: u32,
    stop_flag: Arc<AtomicBool>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut collector = MetricsCollector::new();
        // Prime CPU delta baseline quickly
        let initial = collector.sample_once();
        if let Ok(mut guard) = shared.write() {
            *guard = initial;
        }
        thread::sleep(Duration::from_millis(180));

        while !stop_flag.load(Ordering::Relaxed) {
            let snap = collector.sample_once();
            if let Ok(mut guard) = shared.write() {
                *guard = snap;
            }
            unsafe {
                let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
                let _ = PostMessageW(hwnd, msg_id, WPARAM(0), LPARAM(0));
            }

            let target_ms = refresh_ms.load(Ordering::Relaxed).clamp(250, 10000);
            let mut slept = 0u64;
            while slept < target_ms && !stop_flag.load(Ordering::Relaxed) {
                let step = (target_ms - slept).min(100);
                thread::sleep(Duration::from_millis(step));
                slept += step;
            }
        }
    })
}
