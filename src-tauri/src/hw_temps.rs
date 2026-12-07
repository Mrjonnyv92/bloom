//! CPU and GPU temperatures for the notch status widgets.
//!
//! CPU: the ACPI thermal zones Windows exposes through the "Thermal Zone
//! Information" performance counter (Kelvin, no admin rights needed). The
//! hottest zone is reported; on most laptops that is the CPU package zone.
//!
//! GPU: NVIDIA's NVML, loaded at runtime from System32 so machines without an
//! NVIDIA driver simply report no GPU reading.

use serde::Serialize;
use std::sync::OnceLock;

#[derive(Serialize, Clone, Copy, Default)]
pub struct GpuStats {
    /// Degrees Celsius.
    pub temp: Option<u32>,
    /// Core utilization, 0-100.
    pub usage: Option<u32>,
}

/// Kelvin to Celsius, rejecting readings no real sensor reports.
fn kelvin_to_celsius(kelvin: f64) -> Option<f64> {
    let celsius = kelvin - 273.15;
    (celsius.is_finite() && (1.0..=150.0).contains(&celsius)).then_some(celsius)
}

fn read_cpu_temp() -> Option<f64> {
    use windows::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
        PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
        PDH_MORE_DATA,
    };

    unsafe {
        let mut query = PDH_HQUERY::default();
        if PdhOpenQueryW(windows::core::PCWSTR::null(), 0, &mut query) != 0 {
            return None;
        }
        let result = (|| {
            let mut counter = PDH_HCOUNTER::default();
            if PdhAddEnglishCounterW(
                query,
                windows::core::w!("\\Thermal Zone Information(*)\\Temperature"),
                0,
                &mut counter,
            ) != 0
                || PdhCollectQueryData(query) != 0
            {
                return None;
            }
            let (mut bytes, mut count) = (0u32, 0u32);
            if PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None)
                != PDH_MORE_DATA
            {
                return None;
            }
            // The buffer holds the items followed by their instance-name strings.
            let item_size = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let mut buffer =
                vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); (bytes as usize).div_ceil(item_size)];
            if PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                Some(buffer.as_mut_ptr()),
            ) != 0
            {
                return None;
            }
            buffer
                .iter()
                .take(count as usize)
                .filter(|item| item.FmtValue.CStatus == 0)
                .filter_map(|item| kelvin_to_celsius(item.FmtValue.Anonymous.doubleValue))
                .reduce(f64::max)
        })();
        let _ = PdhCloseQuery(query);
        result
    }
}

/// Async and off the main thread: a sync command runs on the UI thread, and
/// the first query can take a second while Windows starts the counters,
/// holding up window creation at startup.
#[tauri::command]
pub async fn get_cpu_temp() -> Option<u32> {
    tauri::async_runtime::spawn_blocking(|| read_cpu_temp().map(|c| c.round() as u32))
        .await
        .ok()
        .flatten()
}

// --- NVML ---

#[repr(C)]
#[derive(Default)]
struct NvmlUtilization {
    gpu: u32,
    memory: u32,
}

type NvmlDevice = *mut core::ffi::c_void;
/// What `GetProcAddress` returns once unwrapped from `FARPROC`.
type RawProc = unsafe extern "system" fn() -> isize;
type GetTemperatureFn = unsafe extern "C" fn(NvmlDevice, u32, *mut u32) -> i32;
type GetUtilizationFn = unsafe extern "C" fn(NvmlDevice, *mut NvmlUtilization) -> i32;

struct Nvml {
    device: usize,
    get_temperature: GetTemperatureFn,
    get_utilization: GetUtilizationFn,
}

const NVML_SUCCESS: i32 = 0;
const NVML_TEMPERATURE_GPU: u32 = 0;

/// Loads NVML once and opens the first NVIDIA GPU. `None` when there is no
/// NVIDIA driver or GPU; that result is kept for the life of the process.
fn nvml() -> Option<&'static Nvml> {
    static NVML: OnceLock<Option<Nvml>> = OnceLock::new();
    NVML.get_or_init(|| unsafe {
        use windows::Win32::System::LibraryLoader::{
            GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
        };
        let module = LoadLibraryExW(
            windows::core::w!("nvml.dll"),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .ok()?;
        let init = GetProcAddress(module, windows::core::s!("nvmlInit_v2"))?;
        let by_index = GetProcAddress(module, windows::core::s!("nvmlDeviceGetHandleByIndex_v2"))?;
        let get_temperature =
            GetProcAddress(module, windows::core::s!("nvmlDeviceGetTemperature"))?;
        let get_utilization =
            GetProcAddress(module, windows::core::s!("nvmlDeviceGetUtilizationRates"))?;

        let init = std::mem::transmute::<RawProc, unsafe extern "C" fn() -> i32>(init);
        let by_index = std::mem::transmute::<
            RawProc,
            unsafe extern "C" fn(u32, *mut NvmlDevice) -> i32,
        >(by_index);
        if init() != NVML_SUCCESS {
            return None;
        }
        let mut device: NvmlDevice = std::ptr::null_mut();
        if by_index(0, &mut device) != NVML_SUCCESS || device.is_null() {
            return None;
        }
        Some(Nvml {
            device: device as usize,
            get_temperature: std::mem::transmute::<RawProc, GetTemperatureFn>(get_temperature),
            get_utilization: std::mem::transmute::<RawProc, GetUtilizationFn>(get_utilization),
        })
    })
    .as_ref()
}

/// Off the main thread too: loading NVML and waking a laptop's sleeping GPU
/// can take seconds.
#[tauri::command]
pub async fn get_gpu_stats() -> GpuStats {
    tauri::async_runtime::spawn_blocking(read_gpu_stats)
        .await
        .unwrap_or_default()
}

/// Whether the GPU answered a load query yet; some laptops (Optimus) never
/// do, and asking again on every poll only costs time.
static UTILIZATION_WORKS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn read_gpu_stats() -> GpuStats {
    use std::sync::atomic::Ordering;
    let Some(nvml) = nvml() else {
        return GpuStats::default();
    };
    let device = nvml.device as NvmlDevice;
    let mut stats = GpuStats::default();
    unsafe {
        let mut temp = 0u32;
        if (nvml.get_temperature)(device, NVML_TEMPERATURE_GPU, &mut temp) == NVML_SUCCESS {
            stats.temp = Some(temp);
        }
        if UTILIZATION_WORKS.load(Ordering::Relaxed) {
            let mut util = NvmlUtilization::default();
            if (nvml.get_utilization)(device, &mut util) == NVML_SUCCESS {
                stats.usage = Some(util.gpu.min(100));
            } else {
                UTILIZATION_WORKS.store(false, Ordering::Relaxed);
            }
        }
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::kelvin_to_celsius;

    #[test]
    fn converts_plausible_kelvin() {
        assert_eq!(kelvin_to_celsius(322.15).map(|c| c.round()), Some(49.0));
    }

    #[test]
    fn rejects_implausible_readings() {
        assert_eq!(kelvin_to_celsius(0.0), None);
        assert_eq!(kelvin_to_celsius(273.15), None);
        assert_eq!(kelvin_to_celsius(500.0), None);
        assert_eq!(kelvin_to_celsius(f64::NAN), None);
    }
}
