//! Brazilian Portuguese (pt-BR) numeric & telemetry formatting helpers.

/// Formats a floating-point number with pt-BR thousand separator (`.`) and decimal comma (`,`).
pub fn fmt_pt_f64(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let neg = value < 0.0;
    let abs = value.abs();
    let raw = format!("{:.*}", decimals, abs);
    let mut parts = raw.split('.');
    let int_part = parts.next().unwrap_or("0");
    let frac_part = parts.next();

    let mut grouped = String::with_capacity(int_part.len() + int_part.len() / 3 + 8);
    if neg {
        grouped.push('-');
    }
    let bytes = int_part.as_bytes();
    let len = bytes.len();
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            grouped.push('.');
        }
        grouped.push(b as char);
    }
    if let Some(frac) = frac_part {
        if decimals > 0 {
            grouped.push(',');
            grouped.push_str(frac);
        }
    }
    grouped
}

/// Formats an integer with pt-BR thousand separator (`.`).
pub fn fmt_pt_u64(value: u64) -> String {
    let s = value.to_string();
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + len / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push('.');
        }
        out.push(b as char);
    }
    out
}

/// Formats percentage like Windows 11 pt-BR Task Manager (`0%`, `1,9%`, `23,7%`, `100%`).
pub fn fmt_pct_cell(pct: f32) -> String {
    if !pct.is_finite() || pct < 0.05 {
        "0%".to_string()
    } else if pct >= 99.95 {
        "100%".to_string()
    } else {
        format!("{}%", fmt_pt_f64(pct as f64, 1))
    }
}

/// Formats header integer percentage (`22%`, `67%`, `2%`).
pub fn fmt_pct_header(pct: f32) -> String {
    if !pct.is_finite() || pct <= 0.0 {
        "0%".to_string()
    } else {
        let clamped = pct.clamp(0.0, 100.0).round() as u32;
        format!("{}%", clamped)
    }
}

/// Formats memory bytes in MB matching Image 2 (`1.289,9 MB`, `73,7 MB`, `0,4 MB`).
pub fn fmt_mem_mb(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    format!("{} MB", fmt_pt_f64(mb, 1))
}

/// Formats memory bytes in GB (`10,7 GB`, `15,9 GB`) or MB if < 1 GB.
pub fn fmt_bytes_human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const TB: f64 = 1024.0 * 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{} TB", fmt_pt_f64(b / TB, 2))
    } else if b >= GB {
        format!("{} GB", fmt_pt_f64(b / GB, 1))
    } else if b >= MB {
        format!("{} MB", fmt_pt_f64(b / MB, 1))
    } else if b >= KB {
        format!("{} KB", fmt_pt_f64(b / KB, 0))
    } else {
        format!("{} B", bytes)
    }
}

/// Formats disk transfer rate in MB/s matching Image 2 (`0 MB/s`, `0,1 MB/s`, `9,0 MB/s`).
pub fn fmt_disk_mbs(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() || bytes_per_sec <= 0.0 {
        return "0 MB/s".to_string();
    }
    let mbs = bytes_per_sec / (1024.0 * 1024.0);
    if mbs < 0.05 {
        "0 MB/s".to_string()
    } else {
        format!("{} MB/s", fmt_pt_f64(mbs, 1))
    }
}

/// Formats disk transfer rate with adaptive units for Performance detail view (KB/s or MB/s).
pub fn fmt_disk_rate_perf(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() || bytes_per_sec <= 0.0 {
        return "0 KB/s".to_string();
    }
    let kbs = bytes_per_sec / 1024.0;
    if kbs >= 1024.0 {
        format!("{} MB/s", fmt_pt_f64(kbs / 1024.0, 1))
    } else {
        format!("{} KB/s", fmt_pt_f64(kbs, 1))
    }
}

/// Formats network throughput in Mbps matching Image 2 (`0 Mbps`, `0,1 Mbps`, `2,5 Mbps`).
pub fn fmt_net_mbps_cell(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() || bytes_per_sec <= 0.0 {
        return "0 Mbps".to_string();
    }
    let mbps = (bytes_per_sec * 8.0) / 1_000_000.0;
    if mbps < 0.05 {
        "0 Mbps".to_string()
    } else {
        format!("{} Mbps", fmt_pt_f64(mbps, 1))
    }
}

/// Formats network throughput adaptively for Performance view (`0 Kbps`, `128 Kbps`, `2,5 Mbps`).
pub fn fmt_net_rate_perf(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() || bytes_per_sec <= 0.0 {
        return "0 Kbps".to_string();
    }
    let bps = bytes_per_sec * 8.0;
    if bps >= 1_000_000_000.0 {
        format!("{} Gbps", fmt_pt_f64(bps / 1_000_000_000.0, 2))
    } else if bps >= 1_000_000.0 {
        format!("{} Mbps", fmt_pt_f64(bps / 1_000_000.0, 1))
    } else {
        format!("{} Kbps", fmt_pt_f64(bps / 1_000.0, 0))
    }
}

/// Formats network link speed in bits/sec (`576 Mbps`, `1,0 Gbps`).
pub fn fmt_link_speed(bits_per_sec: u64) -> String {
    if bits_per_sec == 0 {
        return "—".to_string();
    }
    let bps = bits_per_sec as f64;
    if bps >= 1_000_000_000.0 {
        format!("{} Gbps", fmt_pt_f64(bps / 1_000_000_000.0, 1))
    } else if bps >= 1_000_000.0 {
        format!("{} Mbps", fmt_pt_f64(bps / 1_000_000.0, 0))
    } else {
        format!("{} Kbps", fmt_pt_f64(bps / 1_000.0, 0))
    }
}

/// Formats CPU frequency in GHz (`2,84 GHz`).
pub fn fmt_ghz(mhz: f64) -> String {
    if !mhz.is_finite() || mhz <= 0.0 {
        return "—".to_string();
    }
    format!("{} GHz", fmt_pt_f64(mhz / 1000.0, 2))
}

/// Formats uptime milliseconds as `D:HH:MM:SS` matching Windows Task Manager.
pub fn fmt_uptime(uptime_ms: u64) -> String {
    let total_secs = uptime_ms / 1000;
    let days = total_secs / 86400;
    let hours = (total_secs % 86400) / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    format!("{}:{:02}:{:02}:{:02}", days, hours, mins, secs)
}

/// Formats accumulated CPU time in seconds as `H:MM:SS`.
pub fn fmt_cpu_time(total_secs: f64) -> String {
    if !total_secs.is_finite() || total_secs <= 0.0 {
        return "0:00:00".to_string();
    }
    let s = total_secs as u64;
    let h = s / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    format!("{}:{:02}:{:02}", h, m, sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pt_br_number_formatting() {
        assert_eq!(fmt_pt_f64(1289.9, 1), "1.289,9");
        assert_eq!(fmt_pt_f64(73.7, 1), "73,7");
        assert_eq!(fmt_pt_f64(0.0, 1), "0,0");
        assert_eq!(fmt_pt_f64(1_234_567.89, 2), "1.234.567,89");
        assert_eq!(fmt_pt_f64(f64::NAN, 1), "0");
        assert_eq!(fmt_pt_f64(f64::INFINITY, 1), "0");
        assert_eq!(fmt_pt_u64(1234567), "1.234.567");
        assert_eq!(fmt_pt_u64(0), "0");
    }

    #[test]
    fn test_pct_and_rates() {
        assert_eq!(fmt_pct_cell(0.0), "0%");
        assert_eq!(fmt_pct_cell(0.04), "0%");
        assert_eq!(fmt_pct_cell(1.9), "1,9%");
        assert_eq!(fmt_pct_cell(100.0), "100%");
        assert_eq!(fmt_pct_cell(f32::NAN), "0%");
        assert_eq!(fmt_pct_header(22.4), "22%");
        assert_eq!(fmt_pct_header(120.0), "100%");
        assert_eq!(fmt_pct_header(-5.0), "0%");
        assert_eq!(fmt_mem_mb(1_352_558_182), "1.289,9 MB");
        assert_eq!(fmt_disk_mbs(0.0), "0 MB/s");
        assert_eq!(fmt_disk_mbs(104_858.0), "0,1 MB/s");
        assert_eq!(fmt_net_mbps_cell(312_500.0), "2,5 Mbps");
        assert_eq!(fmt_net_rate_perf(16_000.0), "128 Kbps");
    }

    #[test]
    fn test_uptime_formatting() {
        assert_eq!(fmt_uptime(0), "0:00:00:00");
        assert_eq!(fmt_uptime((2 * 86400 + 5 * 3600 + 9 * 60 + 4) * 1000), "2:05:09:04");
        assert_eq!(fmt_ghz(2840.0), "2,84 GHz");
        assert_eq!(fmt_ghz(0.0), "—");
    }
}
