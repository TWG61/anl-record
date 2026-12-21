//! How busy the processor and a graphics card are, for the automatic encoder choice.

use crate::GpuContext;
use anl_core::SystemLoad;
use std::collections::HashMap;
use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
};
use windows::Win32::System::Threading::GetSystemTimes;

fn ticks(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

fn cpu_times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    // Kernel time includes idle time.
    Some((ticks(idle), ticks(kernel) + ticks(user)))
}

/// Windows' "GPU Engine" counters, summed over every program, for one card.
struct GpuEngines {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    luid: String,
}

impl GpuEngines {
    fn open(luid: String) -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        let mut counter = PDH_HCOUNTER::default();
        unsafe {
            if PdhOpenQueryW(None, 0, &mut query) != 0 {
                return None;
            }
            if PdhAddEnglishCounterW(query, w!("\\GPU Engine(*)\\Utilization Percentage"), 0, &mut counter) != 0
                || PdhCollectQueryData(query) != 0
            {
                PdhCloseQuery(query);
                return None;
            }
        }
        Some(Self { query, counter, luid })
    }

    /// (busiest drawing/compute engine, video encoder) since the last call, 0.0..=1.0.
    fn read(&self) -> Option<(f32, Option<f32>)> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let (mut size, mut count) = (0u32, 0u32);
            let r = PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, None);
            if r != PDH_MORE_DATA || size == 0 {
                return None;
            }
            let item = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) != 0 {
                return None;
            }
            debug_assert!(count as usize * item <= buf.len() * 8);
            // Instance names: pid_1234_luid_0x00000000_0x0000d1f2_phys_0_eng_3_engtype_VideoEncode
            let mut per_engine: HashMap<String, f64> = HashMap::new();
            for i in 0..count as usize {
                let it = &*items.add(i);
                if it.FmtValue.CStatus != 0 {
                    continue;
                }
                let Ok(name) = it.szName.to_string() else { continue };
                let name = name.to_ascii_lowercase();
                let Some(at) = name.find(&self.luid) else { continue };
                let engine = name[at..].to_string();
                *per_engine.entry(engine).or_default() += it.FmtValue.Anonymous.doubleValue;
            }
            let pick = |kinds: &[&str]| {
                per_engine
                    .iter()
                    .filter(|(k, _)| kinds.iter().any(|t| k.ends_with(t)))
                    .map(|(_, v)| (*v / 100.0).clamp(0.0, 1.0) as f32)
                    .fold(None, |m: Option<f32>, v| Some(m.map_or(v, |m| m.max(v))))
            };
            let draw = pick(&["engtype_3d", "engtype_compute"]).unwrap_or(0.0);
            let encode = pick(&["engtype_videoencode"]);
            Some((draw, encode))
        }
    }
}

impl Drop for GpuEngines {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

/// The name part Windows' GPU counters use for the card `gpu`.
pub fn counter_tag(gpu: &GpuContext) -> Option<String> {
    let desc = unsafe { gpu.adapter.GetDesc1() }.ok()?;
    Some(format!("luid_0x{:08x}_0x{:08x}", desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart))
}

/// Measures the processor and the card with counter tag `card` over `window` (the thread sleeps meanwhile).
pub fn system_load(card: Option<String>, window: Duration) -> SystemLoad {
    let engines = card.and_then(GpuEngines::open);
    let before = cpu_times();
    std::thread::sleep(window);
    let after = cpu_times();
    let cpu_busy = match (before, after) {
        (Some((i0, t0)), Some((i1, t1))) if t1 > t0 => 1.0 - (i1.saturating_sub(i0)) as f32 / (t1 - t0) as f32,
        _ => 0.0,
    };
    let (gpu_busy, encoder_busy) = match engines.as_ref().and_then(|e| e.read()) {
        Some((d, e)) => (Some(d), e),
        None => (None, None),
    };
    SystemLoad {
        cpu_busy: cpu_busy.clamp(0.0, 1.0),
        logical_cores: std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(4),
        gpu_busy,
        encoder_busy,
    }
}
