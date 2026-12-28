use std::ffi::{CStr, c_char, c_int, c_uint, c_ulonglong};
use std::ptr::{null, null_mut};
use windows::core::{PCWSTR, s, w};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PdhAddEnglishCounterW,
    PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};

const NVML_SUCCESS: c_int = 0;
const NVML_TEMPERATURE_GPU: c_uint = 0;

#[repr(C)]
#[derive(Default)]
struct NvmlUtilization {
    gpu: c_uint,
    memory: c_uint,
}

#[repr(C)]
#[derive(Default)]
struct NvmlMemory {
    total: c_ulonglong,
    free: c_ulonglong,
    used: c_ulonglong,
}

type FnNvmlInit = unsafe extern "C" fn() -> c_int;
type FnNvmlShutdown = unsafe extern "C" fn() -> c_int;
type FnNvmlDeviceGetCount = unsafe extern "C" fn(*mut c_uint) -> c_int;
type FnNvmlDeviceGetHandleByIndex = unsafe extern "C" fn(c_uint, *mut *mut std::ffi::c_void) -> c_int;
type FnNvmlDeviceGetName =
    unsafe extern "C" fn(*mut std::ffi::c_void, *mut c_char, c_uint) -> c_int;
type FnNvmlDeviceGetUtilizationRates =
    unsafe extern "C" fn(*mut std::ffi::c_void, *mut NvmlUtilization) -> c_int;
type FnNvmlDeviceGetTemperature =
    unsafe extern "C" fn(*mut std::ffi::c_void, c_uint, *mut c_uint) -> c_int;
type FnNvmlDeviceGetMemoryInfo =
    unsafe extern "C" fn(*mut std::ffi::c_void, *mut NvmlMemory) -> c_int;

#[derive(Debug, Clone, Default)]
pub struct GpuSample {
    pub usage: Option<f32>,
    pub temp: Option<f32>,
    pub vram_used_gb: Option<f32>,
    pub vram_total_gb: Option<f32>,
    pub name: Option<String>,
}

struct NvmlSampler {
    module: HMODULE,
    device: *mut std::ffi::c_void,
    name: Option<String>,
    fn_shutdown: FnNvmlShutdown,
    fn_get_util: FnNvmlDeviceGetUtilizationRates,
    fn_get_temp: FnNvmlDeviceGetTemperature,
    fn_get_mem: FnNvmlDeviceGetMemoryInfo,
}

unsafe impl Send for NvmlSampler {}

impl NvmlSampler {
    unsafe fn try_load() -> Option<Self> {
        let candidates = [
            w!("nvml.dll"),
            w!("C:\\Windows\\System32\\nvml.dll"),
            w!("C:\\Program Files\\NVIDIA Corporation\\NVSMI\\nvml.dll"),
        ];

        let mut module = HMODULE::default();
        for path in candidates {
            if let Ok(m) = LoadLibraryW(path) {
                module = m;
                break;
            }
        }
        if module.is_invalid() {
            return None;
        }

        macro_rules! load_fn {
            ($sym:expr, $ty:ty) => {
                match GetProcAddress(module, $sym) {
                    Some(p) => std::mem::transmute::<_, $ty>(p),
                    None => {
                        let _ = FreeLibrary(module);
                        return None;
                    }
                }
            };
        }

        let fn_init: FnNvmlInit = load_fn!(s!("nvmlInit_v2"), FnNvmlInit);
        let fn_shutdown: FnNvmlShutdown = load_fn!(s!("nvmlShutdown"), FnNvmlShutdown);
        let fn_get_count: FnNvmlDeviceGetCount =
            load_fn!(s!("nvmlDeviceGetCount_v2"), FnNvmlDeviceGetCount);
        let fn_get_handle: FnNvmlDeviceGetHandleByIndex =
            load_fn!(s!("nvmlDeviceGetHandleByIndex_v2"), FnNvmlDeviceGetHandleByIndex);
        let fn_get_name: FnNvmlDeviceGetName =
            load_fn!(s!("nvmlDeviceGetName"), FnNvmlDeviceGetName);
        let fn_get_util: FnNvmlDeviceGetUtilizationRates =
            load_fn!(s!("nvmlDeviceGetUtilizationRates"), FnNvmlDeviceGetUtilizationRates);
        let fn_get_temp: FnNvmlDeviceGetTemperature =
            load_fn!(s!("nvmlDeviceGetTemperature"), FnNvmlDeviceGetTemperature);
        let fn_get_mem: FnNvmlDeviceGetMemoryInfo =
            load_fn!(s!("nvmlDeviceGetMemoryInfo"), FnNvmlDeviceGetMemoryInfo);

        if fn_init() != NVML_SUCCESS {
            let _ = FreeLibrary(module);
            return None;
        }

        let mut count: c_uint = 0;
        if fn_get_count(&mut count) != NVML_SUCCESS || count == 0 {
            let _ = fn_shutdown();
            let _ = FreeLibrary(module);
            return None;
        }

        let mut device: *mut std::ffi::c_void = null_mut();
        if fn_get_handle(0, &mut device) != NVML_SUCCESS || device.is_null() {
            let _ = fn_shutdown();
            let _ = FreeLibrary(module);
            return None;
        }

        let mut name_buf = [0 as c_char; 96];
        let name = if fn_get_name(device, name_buf.as_mut_ptr(), name_buf.len() as c_uint)
            == NVML_SUCCESS
        {
            let raw = CStr::from_ptr(name_buf.as_ptr())
                .to_string_lossy()
                .trim()
                .to_string();
            if raw.is_empty() {
                None
            } else {
                Some(raw)
            }
        } else {
            None
        };

        Some(Self {
            module,
            device,
            name,
            fn_shutdown,
            fn_get_util,
            fn_get_temp,
            fn_get_mem,
        })
    }

    fn sample(&self) -> GpuSample {
        unsafe {
            let mut util = NvmlUtilization::default();
            let usage = if (self.fn_get_util)(self.device, &mut util) == NVML_SUCCESS {
                Some((util.gpu as f32).clamp(0.0, 100.0))
            } else {
                None
            };

            let mut temp_val: c_uint = 0;
            let temp = if (self.fn_get_temp)(self.device, NVML_TEMPERATURE_GPU, &mut temp_val)
                == NVML_SUCCESS
            {
                Some(temp_val as f32)
            } else {
                None
            };

            let mut mem = NvmlMemory::default();
            let (vram_used_gb, vram_total_gb) =
                if (self.fn_get_mem)(self.device, &mut mem) == NVML_SUCCESS && mem.total > 0 {
                    let gib = 1024.0 * 1024.0 * 1024.0;
                    (
                        Some((mem.used as f64 / gib) as f32),
                        Some((mem.total as f64 / gib) as f32),
                    )
                } else {
                    (None, None)
                };

            GpuSample {
                usage,
                temp,
                vram_used_gb,
                vram_total_gb,
                name: self.name.clone(),
            }
        }
    }
}

impl Drop for NvmlSampler {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.fn_shutdown)();
            let _ = FreeLibrary(self.module);
        }
    }
}

struct PdhGpuSampler {
    query: isize,
    counter: isize,
    primed: bool,
}

unsafe impl Send for PdhGpuSampler {}

impl PdhGpuSampler {
    fn try_new() -> Option<Self> {
        unsafe {
            let mut query: isize = 0;
            if PdhOpenQueryW(PCWSTR(null()), 0, &mut query) != 0 {
                return None;
            }
            let mut counter: isize = 0;
            if PdhAddEnglishCounterW(
                query,
                w!("\\GPU Engine(*)\\Utilization Percentage"),
                0,
                &mut counter,
            ) != 0
            {
                let _ = PdhCloseQuery(query);
                return None;
            }
            let _ = PdhCollectQueryData(query);
            Some(Self {
                query,
                counter,
                primed: true,
            })
        }
    }

    fn sample(&mut self) -> GpuSample {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return GpuSample::default();
            }
            if !self.primed {
                self.primed = true;
                return GpuSample::default();
            }

            let mut buf_size = 0u32;
            let mut item_count = 0u32;
            let _ = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                None,
            );
            if buf_size == 0 || item_count == 0 {
                return GpuSample::default();
            }

            let mut buf = vec![0u8; buf_size as usize];
            let items_ptr = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                Some(items_ptr),
            ) != 0
            {
                return GpuSample::default();
            }

            let items = std::slice::from_raw_parts(items_ptr, item_count as usize);
            let mut total = 0.0f64;
            for item in items {
                if item.FmtValue.CStatus == 0 {
                    total += item.FmtValue.Anonymous.doubleValue;
                }
            }

            GpuSample {
                usage: Some((total as f32).clamp(0.0, 100.0)),
                ..Default::default()
            }
        }
    }
}

impl Drop for PdhGpuSampler {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}

pub struct GpuSampler {
    nvml: Option<NvmlSampler>,
    pdh: Option<PdhGpuSampler>,
}

impl GpuSampler {
    pub fn new() -> Self {
        let nvml = unsafe { NvmlSampler::try_load() };
        let pdh = if nvml.is_none() {
            PdhGpuSampler::try_new()
        } else {
            None
        };
        Self { nvml, pdh }
    }

    pub fn sample(&mut self) -> GpuSample {
        if let Some(ref nvml) = self.nvml {
            return nvml.sample();
        }
        if let Some(ref mut pdh) = self.pdh {
            return pdh.sample();
        }
        GpuSample::default()
    }
}
