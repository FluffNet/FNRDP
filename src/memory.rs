//! Teardown reclamation and read-only Linux memory diagnostics.
//! Allocator reclamation runs on teardown only, never on a frame or idle timer.
pub fn release_unused() {
    #[cfg(all(target_os="linux",target_env="gnu"))]
    unsafe {
        unsafe extern "C" {fn malloc_trim(pad:usize)->i32;}
        malloc_trim(0);
    }
}

fn kib(text: &str, field: &str) -> Option<u64> {
    let line = text.lines().find_map(|line| line.strip_prefix(field))?;
    let mut words = line.split_whitespace();
    let value = words.next()?.parse().ok()?;
    (words.next()? == "kB").then_some(value)
}

/// Best-effort measurements, not a memory limit or a reason to end a session.
pub fn diagnostic() -> Option<String> {
    let process = std::fs::read_to_string("/proc/self/status").ok()?;
    let system = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    Some(format!("rss={} KiB peak={} KiB virtual={} KiB available={} KiB",
        kib(&process, "VmRSS:")?, kib(&process, "VmHWM:")?,
        kib(&process, "VmSize:")?, kib(&system, "MemAvailable:").unwrap_or(0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proc_measurements_use_exact_fields_and_explicit_units() {
        let status = "VmRSS:  2048 kB\nVmHWM: 4096 kB\nVmSize: 1000000 kB\n";
        assert_eq!(kib(status, "VmRSS:"), Some(2048));
        assert_eq!(kib(status, "VmSize:"), Some(1000000));
        assert_eq!(kib(status, "VmPeak:"), None);
        assert_eq!(kib("VmRSS: invalid kB", "VmRSS:"), None);
        assert_eq!(kib("VmRSS: 10 MB", "VmRSS:"), None);
    }
}
