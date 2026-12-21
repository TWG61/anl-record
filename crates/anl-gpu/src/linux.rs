//! Linux: the graphics cards in the machine (read from /sys) and how busy the processor
//! and a card are, for the automatic encoder choice.

use anl_core::SystemLoad;
use std::ffi::{c_char, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const NVIDIA: u32 = 0x10DE;
const AMD: u32 = 0x1002;
const INTEL: u32 = 0x8086;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub vendor_id: u32,
    /// `/dev/dri/renderD128`, what VA-API opens.
    pub render_node: Option<PathBuf>,
    /// `0000:01:00.0`, how NVIDIA's management library names the card.
    pub pci_slot: Option<String>,
    /// The card's folder in /sys.
    pub sysfs: PathBuf,
}

/// Every graphics card once, cards with a render node first (in node order).
pub fn cards() -> Vec<Card> {
    static CARDS: OnceLock<Vec<Card>> = OnceLock::new();
    CARDS.get_or_init(|| scan(Path::new("/sys/class/drm"), Path::new("/dev/dri"))).clone()
}

fn scan(drm: &Path, dev_dir: &Path) -> Vec<Card> {
    let mut out: Vec<Card> = Vec::new();
    let Ok(rd) = std::fs::read_dir(drm) else { return out };
    let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort_by_key(|n| (!n.starts_with("renderD"), n.len(), n.clone()));
    for n in &names {
        // card0-HDMI-A-1 and the like are connectors, not cards.
        if !(n.starts_with("renderD") || (n.starts_with("card") && !n.contains('-'))) {
            continue;
        }
        let dev = drm.join(n).join("device");
        let Some(vendor_id) = read_hex(&dev.join("vendor")) else { continue };
        let real = std::fs::canonicalize(&dev).unwrap_or(dev.clone());
        if out.iter().any(|c| c.sysfs == real) {
            continue;
        }
        let device_id = read_hex(&dev.join("device")).unwrap_or(0);
        let driver = uevent(&dev, "DRIVER");
        out.push(Card {
            name: pci_name(vendor_id, device_id).unwrap_or_else(|| fallback_name(vendor_id, driver.as_deref())),
            vendor_id,
            render_node: n.starts_with("renderD").then(|| dev_dir.join(n)),
            pci_slot: uevent(&dev, "PCI_SLOT_NAME"),
            sysfs: real,
        });
    }
    out
}

fn read_hex(p: &Path) -> Option<u32> {
    let s = std::fs::read_to_string(p).ok()?;
    u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()
}

fn uevent(dev: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(dev.join("uevent")).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix('=')))
        .map(|v| v.trim().to_string())
}

fn vendor_short(vendor_id: u32) -> Option<&'static str> {
    match vendor_id {
        NVIDIA => Some("NVIDIA"),
        AMD => Some("AMD"),
        INTEL => Some("Intel"),
        _ => None,
    }
}

fn fallback_name(vendor_id: u32, driver: Option<&str>) -> String {
    let vendor = vendor_short(vendor_id).map(str::to_string).unwrap_or_else(|| format!("GPU {vendor_id:04x}"));
    match driver {
        Some(d) => format!("{vendor} ({d})"),
        None => vendor,
    }
}

/// The marketing name from the system's PCI id list, if it is installed.
fn pci_name(vendor_id: u32, device_id: u32) -> Option<String> {
    ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"]
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| name_from_ids(&text, vendor_id, device_id))
}

fn name_from_ids(text: &str, vendor_id: u32, device_id: u32) -> Option<String> {
    let vendor_key = format!("{vendor_id:04x}");
    let device_key = format!("\t{device_id:04x}");
    let mut vendor_name: Option<&str> = None;
    for line in text.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if !line.starts_with('\t') {
            if vendor_name.is_some() {
                break;
            }
            if let Some(rest) = line.strip_prefix(&vendor_key) {
                vendor_name = Some(rest.trim());
            }
        } else if let Some(v) = vendor_name {
            if line.starts_with("\t\t") {
                continue;
            }
            if let Some(rest) = line.strip_prefix(&device_key) {
                let dev = rest.trim();
                // "GA107M [GeForce RTX 3050 Mobile]" -> "GeForce RTX 3050 Mobile"
                let model = match (dev.find('['), dev.rfind(']')) {
                    (Some(a), Some(b)) if b > a + 1 => &dev[a + 1..b],
                    _ => dev,
                };
                let vendor = vendor_short(vendor_id).unwrap_or(v);
                return Some(format!("{vendor} {model}"));
            }
        }
    }
    None
}

// ─────────────────────────── Load ───────────────────────────

/// (idle, total) jiffies of all processors together.
fn cpu_times() -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let line = stat.lines().next()?.strip_prefix("cpu ")?;
    let v: Vec<u64> = line.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if v.len() < 4 {
        return None;
    }
    // user nice system idle iowait irq softirq steal (guest time is already in user).
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    let total: u64 = v.iter().take(8).sum();
    Some((idle, total))
}

/// NVIDIA's management library (installed with the driver), loaded only when needed.
struct Nvml {
    _lib: libloading::Library,
    device: *mut c_void,
    utilization: unsafe extern "C" fn(*mut c_void, *mut [u32; 2]) -> i32,
    encoder: unsafe extern "C" fn(*mut c_void, *mut u32, *mut u32) -> i32,
    shutdown: unsafe extern "C" fn() -> i32,
}

impl Nvml {
    fn open(pci_slot: &str) -> Option<Self> {
        unsafe {
            let lib = libloading::Library::new("libnvidia-ml.so.1").ok()?;
            let init: unsafe extern "C" fn() -> i32 = *lib.get(b"nvmlInit_v2\0").ok()?;
            let by_pci: unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> i32 =
                *lib.get(b"nvmlDeviceGetHandleByPciBusId_v2\0").ok()?;
            let utilization = *lib.get(b"nvmlDeviceGetUtilizationRates\0").ok()?;
            let encoder = *lib.get(b"nvmlDeviceGetEncoderUtilization\0").ok()?;
            let shutdown: unsafe extern "C" fn() -> i32 = *lib.get(b"nvmlShutdown\0").ok()?;
            if init() != 0 {
                return None;
            }
            let id = CString::new(pci_slot).ok()?;
            let mut device = std::ptr::null_mut();
            if by_pci(id.as_ptr(), &mut device) != 0 || device.is_null() {
                shutdown();
                return None;
            }
            Some(Self { _lib: lib, device, utilization, encoder, shutdown })
        }
    }

    /// (drawing, video encoder) busy, 0.0..=1.0.
    fn sample(&self) -> (Option<f32>, Option<f32>) {
        unsafe {
            let mut u = [0u32; 2];
            let gpu = ((self.utilization)(self.device, &mut u) == 0).then(|| u[0] as f32 / 100.0);
            let (mut e, mut period) = (0u32, 0u32);
            let enc = ((self.encoder)(self.device, &mut e, &mut period) == 0).then(|| e as f32 / 100.0);
            (gpu, enc)
        }
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        unsafe {
            (self.shutdown)();
        }
    }
}

/// AMD's driver reports how busy the card is right now.
fn amd_busy(card: &Card) -> Option<f32> {
    let s = std::fs::read_to_string(card.sysfs.join("gpu_busy_percent")).ok()?;
    s.trim().parse::<f32>().ok().map(|p| p / 100.0)
}

fn mean(v: &[f32]) -> Option<f32> {
    (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32)
}

/// Measures for `window` how busy the processor and `card` are.
pub fn system_load(card: Option<Card>, window: Duration) -> SystemLoad {
    let logical_cores = std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(4);
    let nvml = card
        .as_ref()
        .filter(|c| c.vendor_id == NVIDIA)
        .and_then(|c| c.pci_slot.as_deref())
        .and_then(Nvml::open);
    let before = cpu_times();
    let start = Instant::now();
    let (mut gpu, mut enc) = (Vec::new(), Vec::new());
    let step = (window / 6).max(Duration::from_millis(10));
    loop {
        if let Some(n) = &nvml {
            let (g, e) = n.sample();
            gpu.extend(g);
            enc.extend(e);
        } else if let Some(b) = card.as_ref().and_then(amd_busy) {
            gpu.push(b);
        }
        if start.elapsed() >= window {
            break;
        }
        std::thread::sleep(step);
    }
    let cpu_busy = match (before, cpu_times()) {
        (Some((i0, t0)), Some((i1, t1))) if t1 > t0 => 1.0 - (i1.saturating_sub(i0)) as f32 / (t1 - t0) as f32,
        _ => 0.0,
    };
    SystemLoad {
        cpu_busy: cpu_busy.clamp(0.0, 1.0),
        logical_cores,
        gpu_busy: mean(&gpu),
        encoder_busy: mean(&enc),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDS: &str = "# comment\n\
10de  NVIDIA Corporation\n\
\t25a2  GA107M [GeForce RTX 3050 Mobile]\n\
\t\t17aa 3a5e  Some laptop\n\
\t1234  Plain name\n\
1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\
\t1681  Rembrandt [Radeon 680M]\n\
abcd  Other Vendor\n\
\t0001  Thing\n";

    #[test]
    fn names_cards_from_the_pci_list() {
        assert_eq!(name_from_ids(IDS, 0x10de, 0x25a2).as_deref(), Some("NVIDIA GeForce RTX 3050 Mobile"));
        assert_eq!(name_from_ids(IDS, 0x10de, 0x1234).as_deref(), Some("NVIDIA Plain name"));
        assert_eq!(name_from_ids(IDS, 0x1002, 0x1681).as_deref(), Some("AMD Radeon 680M"));
        assert_eq!(name_from_ids(IDS, 0xabcd, 0x0001).as_deref(), Some("Other Vendor Thing"));
        assert_eq!(name_from_ids(IDS, 0x1002, 0x9999), None);
        assert_eq!(fallback_name(0x8086, Some("i915")), "Intel (i915)");
    }

    #[test]
    fn reads_cards_from_a_sys_tree() {
        let root = std::env::temp_dir().join(format!("anl-gpu-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let pci = root.join("devices/pci0000:00/0000:01:00.0");
        std::fs::create_dir_all(&pci).unwrap();
        std::fs::write(pci.join("vendor"), "0x10de\n").unwrap();
        std::fs::write(pci.join("device"), "0x25a2\n").unwrap();
        std::fs::write(pci.join("uevent"), "DRIVER=nvidia\nPCI_SLOT_NAME=0000:01:00.0\n").unwrap();
        let drm = root.join("drm");
        for n in ["card1", "renderD129"] {
            std::fs::create_dir_all(drm.join(n)).unwrap();
            std::os::unix::fs::symlink(&pci, drm.join(n).join("device")).unwrap();
        }
        std::fs::create_dir_all(drm.join("card1-HDMI-A-1")).unwrap();
        let found = scan(&drm, Path::new("/dev/dri"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].vendor_id, 0x10de);
        assert_eq!(found[0].render_node.as_deref(), Some(Path::new("/dev/dri/renderD129")));
        assert_eq!(found[0].pci_slot.as_deref(), Some("0000:01:00.0"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn processor_load_is_a_fraction() {
        let l = system_load(None, Duration::from_millis(50));
        assert!((0.0..=1.0).contains(&l.cpu_busy));
        assert!(l.logical_cores >= 1);
        assert_eq!(l.gpu_busy, None);
    }
}
