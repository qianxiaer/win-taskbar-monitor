use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::time::Instant;
use windows::Win32::Foundation::NO_ERROR;
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

pub struct NetworkSampler {
    prev_totals: HashMap<u64, (u64, u64)>,
    last_sample: Option<Instant>,
}

impl Default for NetworkSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkSampler {
    pub fn new() -> Self {
        Self {
            prev_totals: HashMap::new(),
            last_sample: None,
        }
    }

    /// 采集当前实时网络速率，返回 `(up_bps, down_bps)`（单位：Bytes/s）。
    pub fn sample(&mut self) -> (f64, f64) {
        let mut table_ptr: *mut MIB_IF_TABLE2 = null_mut();
        let err = unsafe { GetIfTable2(&mut table_ptr) };
        if err != NO_ERROR || table_ptr.is_null() {
            return (0.0, 0.0);
        }

        let mut preferred: HashMap<u64, (u64, u64)> = HashMap::new();
        let mut fallback: HashMap<u64, (u64, u64)> = HashMap::new();

        unsafe {
            let count = (*table_ptr).NumEntries as usize;
            let rows = std::slice::from_raw_parts((*table_ptr).Table.as_ptr(), count);

            for row in rows {
                if row.OperStatus != IfOperStatusUp
                    || row.Type == IF_TYPE_SOFTWARE_LOOPBACK
                    || row.Type == IF_TYPE_TUNNEL
                {
                    continue;
                }

                let flags = row.InterfaceAndOperStatusFlags._bitfield;
                let is_hardware = (flags & 0x01) != 0;
                let is_filter = (flags & 0x02) != 0;
                let is_connector = (flags & 0x04) != 0;
                let is_not_media_connected = (flags & 0x10) != 0;

                if is_filter || is_not_media_connected {
                    continue;
                }

                let luid = row.InterfaceLuid.Value;
                let pair = (row.InOctets, row.OutOctets);

                if is_hardware && is_connector {
                    preferred.insert(luid, pair);
                }
                fallback.insert(luid, pair);
            }

            FreeMibTable(table_ptr as *const c_void);
        }

        let current = if !preferred.is_empty() {
            preferred
        } else {
            fallback
        };

        let now = Instant::now();
        let mut up_bps = 0.0_f64;
        let mut down_bps = 0.0_f64;

        if let Some(prev_time) = self.last_sample {
            let dt = now.duration_since(prev_time).as_secs_f64();
            if dt >= 0.05 {
                let mut total_in_delta = 0_u64;
                let mut total_out_delta = 0_u64;

                for (&luid, &(in_now, out_now)) in &current {
                    if let Some(&(in_prev, out_prev)) = self.prev_totals.get(&luid) {
                        if in_now >= in_prev {
                            total_in_delta = total_in_delta.saturating_add(in_now - in_prev);
                        }
                        if out_now >= out_prev {
                            total_out_delta = total_out_delta.saturating_add(out_now - out_prev);
                        }
                    }
                }

                down_bps = total_in_delta as f64 / dt;
                up_bps = total_out_delta as f64 / dt;
            }
        }

        self.prev_totals = current;
        self.last_sample = Some(now);

        (up_bps, down_bps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn test_network_sampler_returns_finite_non_negative() {
        let mut sampler = NetworkSampler::new();
        let first = sampler.sample();
        assert_eq!(first, (0.0, 0.0));

        thread::sleep(Duration::from_millis(200));
        let (up, down) = sampler.sample();
        assert!(up.is_finite() && up >= 0.0);
        assert!(down.is_finite() && down >= 0.0);
    }
}
