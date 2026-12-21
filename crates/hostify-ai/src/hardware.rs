use serde::Serialize;
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub os: String,
    pub arch: String,
    pub cpu_name: Option<String>,
    pub cpu_cores: Option<usize>,
    pub ram_total_bytes: Option<u64>,
    pub ram_available_bytes: Option<u64>,
    pub disk_free_bytes: Option<u64>,
    pub disk_path: String,
    pub gpus: Vec<Gpu>,
    pub checked_at: u64,
    pub notes: Vec<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    pub name: String,
    pub vram_bytes: Option<u64>,
    pub source: String,
}
pub fn probe(data_dir: &Path) -> Hardware {
    let (total, available, disk) = platform(data_dir);
    let (gpus, mut notes) = gpu_probe();
    if total.is_none() {
        notes.push("RAM information unavailable".into());
    }
    if disk.is_none() {
        notes.push("Disk free space unavailable".into());
    }
    Hardware {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        cpu_name: std::env::var("PROCESSOR_IDENTIFIER").ok(),
        cpu_cores: std::thread::available_parallelism().ok().map(usize::from),
        ram_total_bytes: total,
        ram_available_bytes: available,
        disk_free_bytes: disk,
        disk_path: data_dir.display().to_string(),
        gpus,
        checked_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        notes,
    }
}
#[cfg(windows)]
fn platform(path: &Path) -> (Option<u64>, Option<u64>, Option<u64>) {
    use std::os::windows::ffi::OsStrExt;
    #[repr(C)]
    struct Memory {
        len: u32,
        load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page: u64,
        avail_page: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(memory: *mut Memory) -> i32;
        fn GetDiskFreeSpaceExW(
            path: *const u16,
            available: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let mut m = Memory {
        len: std::mem::size_of::<Memory>() as u32,
        load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page: 0,
        avail_page: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended: 0,
    };
    let mut free = 0;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // The structures and pointers remain valid for the duration of these calls.
    let memory_ok = unsafe { GlobalMemoryStatusEx(&mut m) != 0 };
    let disk_ok = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) != 0
    };
    (
        memory_ok.then_some(m.total_phys),
        memory_ok.then_some(m.avail_phys),
        disk_ok.then_some(free),
    )
}
#[cfg(not(windows))]
fn platform(_path: &Path) -> (Option<u64>, Option<u64>, Option<u64>) {
    (None, None, None)
}

// Parse registry values separately so missing and malformed values remain unknown.
#[cfg(any(windows, test))]
fn parse_vram(qword: Option<&[u8]>, dword: Option<&[u8]>) -> (Option<u64>, bool) {
    if let Some(bytes) = qword.and_then(|v| <[u8; 8]>::try_from(v).ok()) {
        let n = u64::from_le_bytes(bytes);
        if n > 0 {
            return (Some(n), false);
        }
    }
    if let Some(bytes) = dword.and_then(|v| <[u8; 4]>::try_from(v).ok()) {
        let n = u32::from_le_bytes(bytes);
        if n > 0 {
            return (Some(u64::from(n)), true);
        }
    }
    (None, false)
}
#[cfg(windows)]
fn gpu_probe() -> (Vec<Gpu>, Vec<String>) {
    use winreg::{
        RegKey,
        enums::{HKEY_LOCAL_MACHINE, REG_DWORD, REG_QWORD},
    };
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}",
    );
    let Ok(key) = key else {
        return (vec![], vec!["GPU registry information unavailable".into()]);
    };
    let mut gpus = Vec::new();
    let mut notes = Vec::new();
    for name in key
        .enum_keys()
        .flatten()
        .filter(|s| s.len() == 4 && s.starts_with("00") && s.bytes().all(|b| b.is_ascii_digit()))
    {
        let Ok(adapter) = key.open_subkey(name) else {
            continue;
        };
        let Ok(desc) = adapter.get_value::<String, _>("DriverDesc") else {
            continue;
        };
        let q = adapter
            .get_raw_value("HardwareInformation.qwMemorySize")
            .ok()
            .filter(|v| v.vtype == REG_QWORD);
        let d = adapter
            .get_raw_value("HardwareInformation.MemorySize")
            .ok()
            .filter(|v| v.vtype == REG_DWORD);
        let (vram, truncated) = parse_vram(
            q.as_ref().map(|v| &v.bytes[..]),
            d.as_ref().map(|v| &v.bytes[..]),
        );
        if truncated {
            notes.push(format!("{desc}: DWORD VRAM value may be truncated"));
        }
        if vram.is_none() {
            notes.push(format!("{desc}: VRAM information unavailable"));
        }
        gpus.push(Gpu {
            name: desc,
            vram_bytes: vram,
            source: "registry".into(),
        });
    }
    if gpus.is_empty() {
        notes.push("GPU registry information unavailable".into());
    }
    (gpus, notes)
}
#[cfg(not(windows))]
fn gpu_probe() -> (Vec<Gpu>, Vec<String>) {
    (vec![], vec!["GPU information unavailable".into()])
}
#[cfg(test)]
mod gpu_tests {
    use super::parse_vram;
    #[test]
    fn parses_registry_memory_values() {
        assert_eq!(
            parse_vram(
                Some(&8589934592u64.to_le_bytes()),
                Some(&1024u32.to_le_bytes())
            ),
            (Some(8589934592), false)
        );
        assert_eq!(
            parse_vram(None, Some(&2147483648u32.to_le_bytes())),
            (Some(2147483648), true)
        );
        assert_eq!(
            parse_vram(Some(&[1, 2]), Some(&[0, 0, 0, 0])),
            (None, false)
        );
    }
}
