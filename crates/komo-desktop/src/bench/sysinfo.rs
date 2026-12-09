//! 机器信息，写进测量报告。

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default)]
pub struct Machine {
    pub model: String,
    pub cpu: String,
    pub os: String,
    pub memory_gib: f64,
    pub logical_cpus: u64,
    pub power_source: String,
}

#[cfg(target_os = "macos")]
fn sysctl_bytes(name: &str) -> Option<Vec<u8>> {
    let name = std::ffi::CString::new(name).ok()?;
    let mut len: libc::size_t = 0;
    // SAFETY: 先用空缓冲查询长度，再用足够大的缓冲读取；指针在调用期间都有效。
    unsafe {
        if libc::sysctlbyname(
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return None;
        }
        let mut buffer = vec![0u8; len];
        if libc::sysctlbyname(
            name.as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return None;
        }
        buffer.truncate(len);
        Some(buffer)
    }
}

#[cfg(target_os = "macos")]
fn sysctl_string(name: &str) -> String {
    sysctl_bytes(name)
        .map(|mut bytes| {
            while bytes.last() == Some(&0) {
                bytes.pop();
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn sysctl_u64(name: &str) -> u64 {
    sysctl_bytes(name)
        .map(|bytes| {
            let mut value = [0u8; 8];
            let n = bytes.len().min(8);
            value[..n].copy_from_slice(&bytes[..n]);
            u64::from_ne_bytes(value)
        })
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
pub fn machine() -> Machine {
    let power_source = std::process::Command::new("pmset")
        .args(["-g", "batt"])
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.lines().take(2).collect::<Vec<_>>().join(" / "))
        .unwrap_or_default();
    Machine {
        model: sysctl_string("hw.model"),
        cpu: sysctl_string("machdep.cpu.brand_string"),
        os: format!(
            "macOS {} ({})",
            sysctl_string("kern.osproductversion"),
            sysctl_string("kern.osversion")
        ),
        memory_gib: sysctl_u64("hw.memsize") as f64 / (1u64 << 30) as f64,
        logical_cpus: sysctl_u64("hw.ncpu") & 0xffff_ffff,
        power_source,
    }
}

#[cfg(not(target_os = "macos"))]
pub fn machine() -> Machine {
    Machine {
        os: std::env::consts::OS.to_string(),
        ..Default::default()
    }
}

/// UTC 时间戳，形如 `20261121-133045`，用作结果目录名。
pub fn utc_timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();
    let (days, time) = (seconds / 86_400, seconds % 86_400);
    let (year, month, day) = civil_from_days(days as i64);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        time / 3600,
        time % 3600 / 60,
        time % 60
    )
}

/// Howard Hinnant 的 civil_from_days：1970-01-01 起的天数 → 公历年月日。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::civil_from_days;

    #[test]
    fn converts_days_to_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_413), (2025, 11, 21));
        assert_eq!(civil_from_days(20_778), (2026, 11, 21));
    }
}
