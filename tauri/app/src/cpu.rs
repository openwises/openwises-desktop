//! 0.3.38: CPU use of this process and of its renderer processes (WebView2 on Windows), as a
//! percentage of all cores since the previous call. Numbers only (the periodic diagnostics sample).
use std::sync::Mutex;
use std::time::Instant;

static LAST: Mutex<Option<(Instant, f64, f64)>> = Mutex::new(None);

/// (app %, renderer %) since the last call (0 on the first call).
pub fn sample() -> (f64, f64) {
    let now = Instant::now();
    let (app, renderer) = (own_cpu_secs(), children_cpu_secs());
    let mut last = LAST.lock().unwrap();
    let out = match *last {
        Some((t, a, r)) => {
            let wall = now.duration_since(t).as_secs_f64().max(0.001);
            let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
            (round1(100.0 * (app - a).max(0.0) / wall / cores), round1(100.0 * (renderer - r).max(0.0) / wall / cores))
        }
        None => (0.0, 0.0),
    };
    *last = Some((now, app, renderer));
    out
}

fn round1(x: f64) -> f64 { (x * 10.0).round() / 10.0 }

#[cfg(unix)]
fn own_cpu_secs() -> f64 {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) } != 0 { return 0.0; }
    let tv = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    tv(ru.ru_utime) + tv(ru.ru_stime)
}

/// Linux: the WebKit web process is a child of this process (finished children are not counted).
#[cfg(target_os = "linux")]
fn children_cpu_secs() -> f64 {
    let me = std::process::id();
    let tick = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
    let mut total = 0.0;
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else { continue };
            let Some(rest) = stat.rsplit_once(") ").map(|x| x.1) else { continue };
            let f: Vec<&str> = rest.split_whitespace().collect();
            if f.len() > 13 && f[1].parse::<u32>().ok() == Some(me) {
                total += (f[11].parse::<f64>().unwrap_or(0.0) + f[12].parse::<f64>().unwrap_or(0.0)) / tick;
            }
        }
    }
    total
}

#[cfg(target_os = "macos")]
fn children_cpu_secs() -> f64 { 0.0 }

#[cfg(windows)]
fn own_cpu_secs() -> f64 {
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    process_secs(unsafe { GetCurrentProcess() }).unwrap_or(0.0)
}

#[cfg(windows)]
fn process_secs(h: windows_sys::Win32::Foundation::HANDLE) -> Option<f64> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetProcessTimes;
    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut c, mut e, mut k, mut u) = (z, z, z, z);
    if unsafe { GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) } == 0 { return None; }
    let v = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
    Some(v(k) + v(u))
}

/// Windows: every process below this one (the WebView2 browser, renderer and GPU processes).
#[cfg(windows)]
fn children_cpu_secs() -> f64 {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE { return 0.0; }
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    let mut pe: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    if unsafe { Process32FirstW(snap, &mut pe) } != 0 {
        loop {
            pairs.push((pe.th32ProcessID, pe.th32ParentProcessID));
            if unsafe { Process32NextW(snap, &mut pe) } == 0 { break; }
        }
    }
    unsafe { CloseHandle(snap) };
    let mut ours = vec![std::process::id()];
    let mut i = 0;
    while i < ours.len() {
        let p = ours[i];
        for &(c, parent) in &pairs { if parent == p && c != p && !ours.contains(&c) { ours.push(c); } }
        i += 1;
    }
    let mut total = 0.0;
    for &pid in ours.iter().skip(1) {
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h.is_null() { continue; }
        total += process_secs(h).unwrap_or(0.0);
        unsafe { CloseHandle(h) };
    }
    total
}
