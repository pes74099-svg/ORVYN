//! Замер памяти и CPU процессов ORVYN (оболочка + WebView2).

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    pub ram_bytes: u64,
    pub cpu_ticks: u64,
    pub procs: u32,
}

fn ft(v: FILETIME) -> u64 {
    ((v.dwHighDateTime as u64) << 32) | v.dwLowDateTime as u64
}

fn usage(h: HANDLE) -> (u64, u64) {
    unsafe {
        // PrivateWorkingSetSize — физические страницы, которые принадлежат
        // только процессу. Это колонка «Память» в диспетчере задач.
        // PrivateUsage (commit) больше: он включает выгруженные и ещё не
        // занятые страницы, поэтому для панели он не подходит.
        let mut mem = PROCESS_MEMORY_COUNTERS_EX2::default();
        mem.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let mut ram = 0u64;
        if GetProcessMemoryInfo(
            h,
            &mut mem as *mut PROCESS_MEMORY_COUNTERS_EX2 as *mut _,
            mem.cb,
        )
        .is_ok()
        {
            ram = mem.PrivateWorkingSetSize as u64;
        }
        let (mut c, mut e, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let mut cpu = 0u64;
        if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).is_ok() {
            cpu = ft(k).saturating_add(ft(u));
        }
        (ram, cpu)
    }
}

/// Физическая память (private working set) и CPU-тики одного процесса.
pub fn process_usage(pid: u32) -> (u64, u64) {
    let Ok(h) = (unsafe {
        OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid)
    }) else {
        return (0, 0);
    };
    let r = usage(h);
    unsafe { let _ = CloseHandle(h); }
    r
}

/// Приватная память одного процесса в байтах (PrivateUsage).
/// Возвращает 0, если процесс не открылся или память не определена.
pub fn private_bytes(pid: u32) -> u64 {
    let Ok(h) = (unsafe {
        OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid)
    }) else {
        return 0;
    };
    let mut mem = PROCESS_MEMORY_COUNTERS_EX::default();
    mem.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let mut ram = 0u64;
    if unsafe {
        GetProcessMemoryInfo(
            h,
            &mut mem as *mut PROCESS_MEMORY_COUNTERS_EX as *mut _,
            mem.cb,
        )
        .is_ok()
    } {
        ram = mem.PrivateUsage as u64;
    }
    unsafe { let _ = CloseHandle(h); }
    ram
}

/// Суммарные показатели оболочки и переданных процессов движка.
pub fn sample(pids: &[u32]) -> Sample {
    let mut all = Vec::with_capacity(pids.len() + 1);
    all.push(std::process::id());
    for p in pids {
        if !all.contains(p) {
            all.push(*p);
        }
    }

    let mut s = Sample::default();
    for pid in all {
        let Ok(h) = (unsafe {
            OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid)
        }) else {
            continue;
        };
        let (ram, cpu) = usage(h);
        unsafe { let _ = CloseHandle(h); }
        if ram > 0 || cpu > 0 {
            s.ram_bytes = s.ram_bytes.saturating_add(ram);
            s.cpu_ticks = s.cpu_ticks.saturating_add(cpu);
            s.procs += 1;
        }
    }
    s
}

/// Процент CPU за интервал (как в диспетчере задач — доля всей машины).
pub fn cpu_percent(prev_ticks: u64, now_ticks: u64, elapsed: std::time::Duration) -> f32 {
    let dt = elapsed.as_nanos() as f64 / 100.0; // тики по 100 нс
    if dt <= 0.0 || now_ticks <= prev_ticks {
        return 0.0;
    }
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1) as f64;
    let pct = (now_ticks - prev_ticks) as f64 / dt * 100.0 / cores;
    ((pct.clamp(0.0, 100.0) * 10.0).round() / 10.0) as f32
}

/// Состояние физической памяти системы (для режима «Авто»).
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemMemory {
    pub total_mb: f64,
    pub free_mb: f64,
    /// Свободно, % от всей памяти.
    pub free_pct: f64,
}

pub fn system_memory() -> SystemMemory {
    let mut m = MEMORYSTATUSEX::default();
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_err() {
        return SystemMemory::default();
    }
    let total_mb = m.ullTotalPhys as f64 / (1024.0 * 1024.0);
    let free_mb = m.ullAvailPhys as f64 / (1024.0 * 1024.0);
    let free_pct = if total_mb > 0.0 { free_mb / total_mb * 100.0 } else { 0.0 };
    SystemMemory { total_mb, free_mb, free_pct }
}

/// Питание: (заряд %, идёт ли зарядка). None — стационарный ПК/нет данных.
pub fn power_status() -> Option<(u32, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() {
        return None;
    }
    if s.BatteryLifePercent == 255 {
        return None;
    }
    Some((s.BatteryLifePercent as u32, s.ACLineStatus == 1))
}
