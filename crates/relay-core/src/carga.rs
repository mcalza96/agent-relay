//! The machine's load measurement: load average, memory and the top
//! processes. One measurement shared by the live panel and by the engine,
//! which appends one sample per minute to `<gestion>/.sesiones/carga.jsonl`.
//! A figure the host cannot give is absent, never invented.

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Map, Value};

fn run_text(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd)
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

/// The 1, 5 and 15 minute load averages; `None` where the host has none
/// (Windows has no load average).
pub fn load_avg() -> Option<(f64, f64, f64)> {
    let text = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .or_else(|| run_text("sysctl", &["-n", "vm.loadavg"]))?;
    let nums: Vec<f64> = text
        .split_whitespace()
        .filter_map(|t| t.trim_matches(|c| c == '{' || c == '}').parse().ok())
        .collect();
    (nums.len() >= 3).then(|| (nums[0], nums[1], nums[2]))
}

/// `mem_total_mb`, `mem_libre_mb` and `mem_recuperable_mb`, those the host
/// reports.
pub fn memory() -> Map<String, Value> {
    let mut m = Map::new();
    let mb = 1024.0 * 1024.0;
    if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
        let get = |k: &str| {
            text.lines()
                .find(|l| l.starts_with(k))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<f64>().ok())
        };
        if let (Some(t), Some(f)) = (get("MemTotal:"), get("MemFree:")) {
            m.insert("mem_total_mb".into(), json!(round1(t / 1024.0)));
            m.insert("mem_libre_mb".into(), json!(round1(f / 1024.0)));
            m.insert(
                "mem_recuperable_mb".into(),
                json!(round1(get("Inactive:").unwrap_or(0.0) / 1024.0)),
            );
        }
        return m;
    }
    let total =
        run_text("sysctl", &["-n", "hw.memsize"]).and_then(|t| t.trim().parse::<f64>().ok());
    let vm = run_text("vm_stat", &[]).unwrap_or_default();
    let page = vm
        .split("page size of ")
        .nth(1)
        .and_then(|r| r.split_whitespace().next())
        .and_then(|n| n.parse::<f64>().ok());
    let pages = |k: &str| {
        vm.lines()
            .find(|l| l.starts_with(&format!("Pages {k}:")))
            .and_then(|l| l.split(':').nth(1))
            .and_then(|v| v.trim().trim_end_matches('.').parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    if let (Some(total), Some(page)) = (total, page) {
        m.insert("mem_total_mb".into(), json!(round1(total / mb)));
        m.insert(
            "mem_libre_mb".into(),
            json!(round1(pages("free") * page / mb)),
        );
        m.insert(
            "mem_recuperable_mb".into(),
            json!(round1(
                (pages("inactive") + pages("occupied by compressor")) * page / mb
            )),
        );
    }
    #[cfg(windows)]
    if let Some(mut sys) = sysinfo::System::new().ok().filter(|_| m.is_empty()) {
        sys.refresh_memory();
        if sys.total_memory() > 0 {
            let free = sys.free_memory();
            m.insert(
                "mem_total_mb".into(),
                json!(round1(sys.total_memory() as f64 / mb)),
            );
            m.insert("mem_libre_mb".into(), json!(round1(free as f64 / mb)));
            m.insert(
                "mem_recuperable_mb".into(),
                json!(round1(
                    sys.available_memory().saturating_sub(free) as f64 / mb
                )),
            );
        }
    }
    m
}

/// The `rows` processes using the most CPU (`pid`, `cpu`, `rss_mb`,
/// `nombre`); `Null` when the process table is unavailable.
pub fn top(rows: usize) -> Value {
    let Some(tabla) = crate::proceso::listar_con_cpu() else {
        return Value::Null;
    };
    let mut all: Vec<(f64, Value)> = tabla
        .iter()
        .map(|p| {
            let cpu = f64::from(p.cpu_percent.unwrap_or(0.0));
            let name = if p.name.is_empty() {
                p.exe
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                Path::new(&p.name)
                    .file_name()
                    .map_or_else(|| p.name.clone(), |n| n.to_string_lossy().into_owned())
            };
            (
                cpu,
                json!({
                    "pid": i64::from(p.pid),
                    "cpu": round1(cpu),
                    "rss_mb": round1(p.rss_bytes as f64 / 1024.0 / 1024.0),
                    "nombre": name,
                }),
            )
        })
        .collect();
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    Value::Array(all.into_iter().take(rows).map(|(_, v)| v).collect())
}

pub fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// The load fields of a sample: `carga_1m/5m/15m`, `ncpu` and the memory
/// fields, each only when measured.
pub fn medir() -> Map<String, Value> {
    let mut row = Map::new();
    if let Some((a, b, c)) = load_avg() {
        row.insert("carga_1m".into(), json!(a));
        row.insert("carga_5m".into(), json!(b));
        row.insert("carga_15m".into(), json!(c));
        let n = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(0);
        row.insert("ncpu".into(), json!(n));
    }
    row.extend(memory());
    row
}
