//! Cheap on-demand metrics: a few /proc reads per request, nothing runs in the background.
use serde_json::{json, Value};
use std::fs;
use std::sync::Mutex;

pub struct CpuState(pub Mutex<Option<(u64, u64)>>); // (busy, total)

fn cpu_times() -> Option<(u64, u64)> {
    let s = fs::read_to_string("/proc/stat").ok()?;
    let line = s.lines().next()?;
    let v: Vec<u64> = line.split_whitespace().skip(1).take(8).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 5 {
        return None;
    }
    let total: u64 = v.iter().sum();
    let idle = v[3] + v[4];
    Some((total - idle, total))
}

fn meminfo(key: &str, s: &str) -> u64 {
    s.lines()
        .find(|l| l.starts_with(key))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|n| n.parse::<u64>().ok())
        .unwrap_or(0)
        * 1024
}

pub fn snapshot(state: &CpuState) -> Value {
    let cpu = cpu_times().and_then(|now| {
        let mut g = state.0.lock().unwrap();
        let prev = g.replace(now);
        prev.and_then(|p| {
            let dt = now.1.saturating_sub(p.1);
            (dt > 0).then(|| (now.0.saturating_sub(p.0)) as f64 * 100.0 / dt as f64)
        })
    });

    let mi = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let (mt, ma) = (meminfo("MemTotal:", &mi), meminfo("MemAvailable:", &mi));
    let (st, sf) = (meminfo("SwapTotal:", &mi), meminfo("SwapFree:", &mi));

    let la = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let p: Vec<&str> = la.split_whitespace().collect();
    let load: Vec<f64> = p.iter().take(3).filter_map(|x| x.parse().ok()).collect();
    let procs = p.get(3).and_then(|x| x.split('/').nth(1)).and_then(|x| x.parse::<u64>().ok());

    let uptime = fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|x| x.parse::<f64>().ok()))
        .unwrap_or(0.0);

    let host = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().to_string();
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);

    let disk = unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(b"/\0".as_ptr() as *const _, &mut s) == 0 {
            let fr = s.f_frsize as u64;
            Some((s.f_blocks as u64 * fr, s.f_bavail as u64 * fr))
        } else {
            None
        }
    };

    json!({
        "host": host,
        "cores": cores,
        "cpu_pct": cpu,
        "load": load,
        "procs": procs,
        "uptime_s": uptime,
        "mem": { "total": mt, "avail": ma },
        "swap": { "total": st, "free": sf },
        "disk": disk.map(|(t, a)| json!({ "total": t, "avail": a })),
    })
}
