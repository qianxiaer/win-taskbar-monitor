use std::ptr::null;
use std::time::{Duration, Instant};
use windows::core::{BSTR, PCWSTR, VARIANT, w};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PdhAddEnglishCounterW,
    PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::Win32::System::Wmi::{
    IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY,
    WbemLocator,
};

struct PdhThermal {
    query: isize,
    counter: isize,
}

unsafe impl Send for PdhThermal {}

impl PdhThermal {
    fn try_new() -> Option<Self> {
        unsafe {
            let mut query: isize = 0;
            if PdhOpenQueryW(PCWSTR(null()), 0, &mut query) != 0 {
                return None;
            }
            let mut counter: isize = 0;
            if PdhAddEnglishCounterW(
                query,
                w!("\\Thermal Zone Information(*)\\Temperature"),
                0,
                &mut counter,
            ) != 0
            {
                let _ = PdhCloseQuery(query);
                return None;
            }
            let _ = PdhCollectQueryData(query);
            Some(Self { query, counter })
        }
    }

    fn sample(&self) -> Option<f32> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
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
                return None;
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
                return None;
            }

            let items = std::slice::from_raw_parts(items_ptr, item_count as usize);
            let mut max_c: Option<f32> = None;
            for item in items {
                if item.FmtValue.CStatus == 0 {
                    let kelvin = item.FmtValue.Anonymous.doubleValue;
                    let celsius = (kelvin - 273.15) as f32;
                    if (5.0..=125.0).contains(&celsius) {
                        max_c = Some(match max_c {
                            Some(prev) => prev.max(celsius),
                            None => celsius,
                        });
                    }
                }
            }
            max_c
        }
    }
}

impl Drop for PdhThermal {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}

pub struct ThermalSampler {
    pdh: Option<PdhThermal>,
    wmi_services: Option<IWbemServices>,
    last_wmi_probe: Option<Instant>,
    com_initialized: bool,
}

unsafe impl Send for ThermalSampler {}

impl ThermalSampler {
    pub fn new() -> Self {
        let com_initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
        let pdh = PdhThermal::try_new();
        let mut s = Self {
            pdh,
            wmi_services: None,
            last_wmi_probe: None,
            com_initialized,
        };
        s.try_connect_wmi();
        s
    }

    fn try_connect_wmi(&mut self) {
        if !self.com_initialized || self.wmi_services.is_some() {
            return;
        }
        if let Some(last) = self.last_wmi_probe {
            if last.elapsed() < Duration::from_secs(60) {
                return;
            }
        }
        self.last_wmi_probe = Some(Instant::now());

        unsafe {
            let locator: IWbemLocator = match CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)
            {
                Ok(l) => l,
                Err(_) => return,
            };

            for ns in ["root\\LibreHardwareMonitor", "root\\OpenHardwareMonitor"] {
                let ns_bstr = BSTR::from(ns);
                if let Ok(svc) = locator.ConnectServer(
                    &ns_bstr,
                    &BSTR::default(),
                    &BSTR::default(),
                    &BSTR::default(),
                    0,
                    &BSTR::default(),
                    None,
                ) {
                    let _ = CoSetProxyBlanket(
                        &svc,
                        10, // RPC_C_AUTHN_WINNT
                        0,  // RPC_C_AUTHZ_NONE
                        None,
                        RPC_C_AUTHN_LEVEL_CALL,
                        RPC_C_IMP_LEVEL_IMPERSONATE,
                        None,
                        EOAC_NONE,
                    );
                    self.wmi_services = Some(svc);
                    return;
                }
            }
        }
    }

    fn sample_wmi_cpu_temp(&mut self) -> Option<f32> {
        self.try_connect_wmi();
        let svc = self.wmi_services.as_ref()?;

        unsafe {
            let lang = BSTR::from("WQL");
            let query = BSTR::from("SELECT Name, Value FROM Sensor WHERE SensorType='Temperature'");
            let enumerator = match svc.ExecQuery(
                &lang,
                &query,
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            ) {
                Ok(e) => e,
                Err(_) => {
                    // LHM/OHM might have exited; clear cached service and fall back
                    self.wmi_services = None;
                    return None;
                }
            };

            let mut package_temp: Option<f32> = None;
            let mut core_max_temp: Option<f32> = None;

            loop {
                let mut objects = [None];
                let mut returned = 0u32;
                let hr = enumerator.Next(2000, &mut objects, &mut returned);
                if hr.is_err() || returned == 0 {
                    break;
                }
                let Some(obj) = objects[0].take() else {
                    break;
                };

                let mut v_name = VARIANT::default();
                let mut v_val = VARIANT::default();
                let got_name = obj.Get(w!("Name"), 0, &mut v_name, None, None).is_ok();
                let got_val = obj.Get(w!("Value"), 0, &mut v_val, None, None).is_ok();

                if got_name && got_val {
                    if let (Ok(name_bstr), Ok(val_f64)) =
                        (BSTR::try_from(&v_name), f64::try_from(&v_val))
                    {
                        let name = name_bstr.to_string();
                        let val = val_f64 as f32;
                        if (5.0..=125.0).contains(&val) {
                            let lower = name.to_ascii_lowercase();
                            if lower.contains("cpu package") || lower.contains("tctl") || lower.contains("tdie") {
                                package_temp = Some(val);
                            } else if lower.contains("core max") || lower.contains("core average") || lower.contains("cpu core") {
                                core_max_temp = Some(match core_max_temp {
                                    Some(prev) => prev.max(val),
                                    None => val,
                                });
                            }
                        }
                    }
                }
            }

            package_temp.or(core_max_temp)
        }
    }

    pub fn sample(&mut self) -> (Option<f32>, &'static str) {
        if let Some(t) = self.sample_wmi_cpu_temp() {
            return (Some(t), "LHM");
        }
        if let Some(ref pdh) = self.pdh {
            if let Some(t) = pdh.sample() {
                return (Some(t), "ACPI");
            }
        }
        (None, "N/A")
    }
}
