#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(target_os = "linux")]
use std::process::Command;
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

#[derive(Debug, Clone)]
pub struct SysSnapshot {
    pub os_name: String,
    pub host_name: String,
    pub cpu_percent: f32,
    pub cpu_brand: String,
    pub cpu_cores: usize,
    pub ram_used_gib: f64,
    pub ram_total_gib: f64,
    pub ram_percent: f32,
    pub swap_used_gib: f64,
    pub swap_total_gib: f64,
    pub gpu_name: String,
    pub gpu_adapter_name: String,
    pub gpu_util_percent: Option<f32>,
    pub gpu_vram_used_mib: Option<u64>,
    pub gpu_vram_total_mib: Option<u64>,
    pub gpu_temp_c: Option<f32>,
    pub uptime_secs: u64,
}

pub struct SysMonitor {
    sys: Option<System>,
    gpu_adapter_name: String,
    last_cpu_refresh: std::time::Instant,
}

impl SysMonitor {
    pub fn new(gpu_adapter_name: String) -> Self {
        let mut sys = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::everything())
                .with_memory(MemoryRefreshKind::everything()),
        )
        .ok();
        if let Some(s) = sys.as_mut() {
            s.refresh_cpu_usage();
        }
        Self {
            sys,
            gpu_adapter_name,
            last_cpu_refresh: std::time::Instant::now(),
        }
    }

    pub fn snapshot(&mut self) -> SysSnapshot {
        let (cpu_percent, cpu_brand, cpu_cores, ram_used, ram_total, swap_used, swap_total) =
            if let Some(sys) = self.sys.as_mut() {
                if self.last_cpu_refresh.elapsed() < std::time::Duration::from_millis(120) {
                    sys.refresh_cpu_usage();
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
                sys.refresh_cpu_usage();
                self.last_cpu_refresh = std::time::Instant::now();
                sys.refresh_memory();

                let cpus = sys.cpus();
                let cpu_cores = cpus.len().max(1);
                let cpu_percent = sys.global_cpu_usage();
                let cpu_brand = cpus
                    .first()
                    .map(|c| c.brand().trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "CPU".to_string());
                (
                    cpu_percent,
                    cpu_brand,
                    cpu_cores,
                    sys.used_memory() as f64,
                    sys.total_memory() as f64,
                    sys.used_swap() as f64,
                    sys.total_swap() as f64,
                )
            } else {
                (0.0, "CPU".to_string(), 1, 0.0, 0.0, 0.0, 0.0)
            };

        let gib = 1024.0 * 1024.0 * 1024.0;
        let ram_used_gib = ram_used / gib;
        let ram_total_gib = ram_total / gib;
        let ram_percent = if ram_total > 0.0 {
            ((ram_used / ram_total) * 100.0) as f32
        } else {
            0.0
        };

        let swap_used_gib = swap_used / gib;
        let swap_total_gib = swap_total / gib;

        let (gpu_name, gpu_util_percent, gpu_vram_used_mib, gpu_vram_total_mib, gpu_temp_c) =
            read_gpu_stats(&self.gpu_adapter_name);
        let os_name = System::long_os_version()
            .ok()
            .or_else(|| System::name().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| std::env::consts::OS.to_string());
        let host_name = System::host_name()
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "localhost".to_string());
        let gpu_adapter_name = if self.gpu_adapter_name.trim().is_empty() {
            gpu_name.clone()
        } else {
            self.gpu_adapter_name.clone()
        };

        SysSnapshot {
            os_name,
            host_name,
            cpu_percent,
            cpu_brand,
            cpu_cores,
            ram_used_gib,
            ram_total_gib,
            ram_percent,
            swap_used_gib,
            swap_total_gib,
            gpu_name,
            gpu_adapter_name,
            gpu_util_percent,
            gpu_vram_used_mib,
            gpu_vram_total_mib,
            gpu_temp_c,
            uptime_secs: System::uptime().unwrap_or(0),
        }
    }
}

#[cfg(target_os = "linux")]
fn read_gpu_stats(
    adapter_name: &str,
) -> (String, Option<f32>, Option<u64>, Option<u64>, Option<f32>) {
    // 1) Try sysfs DRM metrics (works natively on AMD amdgpu & some Intel GPUs without subprocesses)
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !name_str.starts_with("card") || name_str.contains('-') {
                continue;
            }
            let dev = entry.path().join("device");
            let busy = read_u64_file(&dev.join("gpu_busy_percent")).map(|v| v as f32);
            let vram_used =
                read_u64_file(&dev.join("mem_info_vram_used")).map(|b| b / (1024 * 1024));
            let vram_total =
                read_u64_file(&dev.join("mem_info_vram_total")).map(|b| b / (1024 * 1024));
            let temp = read_drm_temp(&dev.join("hwmon"));
            if busy.is_some() || vram_total.is_some() {
                let label = if adapter_name.is_empty() {
                    format!("DRM {name_str}")
                } else {
                    adapter_name.to_string()
                };
                return (label, busy, vram_used, vram_total, temp);
            }
        }
    }

    // 2) Try nvidia-smi if present
    if let Ok(out) = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu",
            "--format=csv,noheader,nounits",
        ])
        .output()
        && out.status.success()
    {
        let txt = String::from_utf8_lossy(&out.stdout);
        if let Some(line) = txt.lines().next() {
            let parts: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
            if parts.len() >= 5 {
                let name = parts[0].to_string();
                let util = parts[1].parse::<f32>().ok();
                let used = parts[2].parse::<u64>().ok();
                let total = parts[3].parse::<u64>().ok();
                let temp = parts[4].parse::<f32>().ok();
                return (name, util, used, total, temp);
            }
        }
    }

    let fallback = if adapter_name.is_empty() {
        "Integrated / Unknown GPU".to_string()
    } else {
        adapter_name.to_string()
    };
    (fallback, None, None, None, None)
}

#[cfg(not(target_os = "linux"))]
fn read_gpu_stats(
    adapter_name: &str,
) -> (String, Option<f32>, Option<u64>, Option<u64>, Option<f32>) {
    let fallback = if adapter_name.is_empty() {
        "Integrated / Unknown GPU".to_string()
    } else {
        adapter_name.to_string()
    };
    (fallback, None, None, None, None)
}

#[cfg(target_os = "linux")]
fn read_u64_file(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse::<u64>().ok()
}

#[cfg(target_os = "linux")]
fn read_drm_temp(hwmon_dir: &Path) -> Option<f32> {
    let entries = fs::read_dir(hwmon_dir).ok()?;
    for entry in entries.flatten() {
        let t_path = entry.path().join("temp1_input");
        if let Some(milli) = read_u64_file(&t_path) {
            return Some(milli as f32 / 1000.0);
        }
    }
    None
}

fn bar(percent: f32, width: usize) -> String {
    let clamped = percent.clamp(0.0, 100.0);
    let filled = ((clamped / 100.0) * width as f32).round() as usize;
    let empty = width.saturating_sub(filled);
    format!("{}{}", "█".repeat(filled), "░".repeat(empty))
}

pub fn format_ansi_snapshot(snap: &SysSnapshot, accent: [u8; 3], is_light: bool) -> String {
    let [ar, ag, ab] = if is_light {
        [(accent[0] as f32 * 0.72) as u8, (accent[1] as f32 * 0.72) as u8, (accent[2] as f32 * 0.72) as u8]
    } else {
        accent
    };
    let acc = format!("\x1b[38;2;{ar};{ag};{ab}m");
    let dim = if is_light {
        "\x1b[38;2;88;106;114m"
    } else {
        "\x1b[38;2;150;162;182m"
    };
    let val = if is_light {
        "\x1b[1;38;2;28;40;48m"
    } else {
        "\x1b[1;38;2;240;246;255m"
    };
    let rst = "\x1b[0m";

    let up_h = snap.uptime_secs / 3600;
    let up_m = (snap.uptime_secs % 3600) / 60;

    let cpu_bar = bar(snap.cpu_percent, 14);
    let ram_bar = bar(snap.ram_percent, 14);

    let gpu_line = match (snap.gpu_util_percent, snap.gpu_vram_used_mib, snap.gpu_vram_total_mib) {
        (Some(u), Some(used), Some(total)) => {
            let vram_pct = if total > 0 {
                (used as f32 / total as f32) * 100.0
            } else {
                0.0
            };
            let temp_str = snap
                .gpu_temp_c
                .map(|t| format!(" {dim}· {t:.0}°C"))
                .unwrap_or_default();
            format!(
                "{acc}│  GPU {rst} {acc}{}{rst} {val}{u:5.1}%{rst}  {dim}VRAM {used}/{total} MiB ({vram_pct:.0}%){temp_str}{rst}",
                bar(u, 14)
            )
        }
        (None, Some(used), Some(total)) => {
            let vram_pct = if total > 0 {
                (used as f32 / total as f32) * 100.0
            } else {
                0.0
            };
            format!(
                "{acc}│  GPU {rst} {acc}{}{rst} {val}{vram_pct:5.1}%{rst}  {dim}VRAM {used}/{total} MiB{rst}",
                bar(vram_pct, 14)
            )
        }
        _ => format!("{acc}│  GPU {rst} {dim}{}{rst}", snap.gpu_name),
    };

    let swap_note = if snap.swap_total_gib > 0.05 {
        format!("  {dim}(Swap {:.1}/{:.1} GiB)", snap.swap_used_gib, snap.swap_total_gib)
    } else {
        String::new()
    };

    format!(
        "\r\n\
         {acc}╭─ FrostyTerm System Snapshot {dim}(up {up_h}h {up_m:02}m){rst}\r\n\
         {acc}│  CPU {rst} {acc}{cpu_bar}{rst} {val}{:5.1}%{rst}  {dim}{} ({} threads){rst}\r\n\
         {acc}│  RAM {rst} {acc}{ram_bar}{rst} {val}{:5.1}%{rst}  {dim}{:.2} / {:.2} GiB{swap_note}{rst}\r\n\
         {gpu_line}\r\n\
         {acc}╰─ {dim}{}{rst}\r\n",
        snap.cpu_percent,
        snap.cpu_brand,
        snap.cpu_cores,
        snap.ram_percent,
        snap.ram_used_gib,
        snap.ram_total_gib,
        snap.gpu_name,
    )
}
