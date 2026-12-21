//! Extra host readings for the Resources page: load, memory split, swap, disk throughput,
//! pressure stall information (PSI) and temperature.
//!
//! Everything here is read from /proc and /sys, the parsers are pure and unit-tested. A reading that
//! this machine does not offer (no swap, a VPS without PSI or temperature sensors) is `None`, and the
//! page hides the chart instead of drawing a flat zero line.

/// First number of /proc/loadavg: the 1-minute load average.
pub fn parse_loadavg(text: &str) -> Option<f64> {
    text.split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
}

/// What /proc/meminfo says, in bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mem {
    pub total: u64,
    pub avail: u64,
    /// Page cache and buffers: memory the kernel gives back when a program asks for it.
    pub cache: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

impl Mem {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.avail)
    }
    pub fn swap_used(&self) -> u64 {
        self.swap_total.saturating_sub(self.swap_free)
    }
    /// Swap in use as a percent of the swap size; `None` when there is no swap.
    pub fn swap_pct(&self) -> Option<f64> {
        (self.swap_total > 0).then(|| self.swap_used() as f64 / self.swap_total as f64 * 100.0)
    }
    pub fn cache_pct(&self) -> f64 {
        self.cache as f64 / self.total.max(1) as f64 * 100.0
    }
}

fn kb(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let rest = l.strip_prefix(key)?.strip_prefix(':')?;
        rest.split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()?
            .checked_mul(1024)
    })
}

pub fn parse_meminfo(text: &str) -> Option<Mem> {
    Some(Mem {
        total: kb(text, "MemTotal")?,
        avail: kb(text, "MemAvailable")?,
        cache: kb(text, "Cached").unwrap_or(0) + kb(text, "Buffers").unwrap_or(0),
        swap_total: kb(text, "SwapTotal").unwrap_or(0),
        swap_free: kb(text, "SwapFree").unwrap_or(0),
    })
}

/// A whole physical disk (sda, vdb, xvda, nvme0n1, mmcblk0), not a partition, loop, RAM, LVM or
/// RAID device: those would count the same bytes twice.
fn is_whole_disk(name: &str) -> bool {
    let letters = |prefix: &str| {
        name.strip_prefix(prefix)
            .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_lowercase()))
    };
    let numbered = |prefix: &str, sep: &str| {
        name.strip_prefix(prefix)
            .is_some_and(|r| match r.split_once(sep) {
                // nvme0n1 / mmcblk0 are whole disks, nvme0n1p1 / mmcblk0p1 are partitions
                Some((a, b)) => {
                    !a.is_empty()
                        && a.bytes().all(|c| c.is_ascii_digit())
                        && !b.is_empty()
                        && b.bytes().all(|c| c.is_ascii_digit())
                }
                None => false,
            })
    };
    letters("sd")
        || letters("vd")
        || letters("xvd")
        || numbered("nvme", "n")
        || name
            .strip_prefix("mmcblk")
            .is_some_and(|r| !r.is_empty() && r.bytes().all(|c| c.is_ascii_digit()))
}

/// (bytes read, bytes written) since boot, summed over the physical disks of /proc/diskstats
/// (sectors are always 512 bytes there).
pub fn parse_diskstats(text: &str) -> Option<(u64, u64)> {
    let mut any = false;
    let (mut r, mut w) = (0u64, 0u64);
    for l in text.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() < 10 || !is_whole_disk(f[2]) {
            continue;
        }
        let (Ok(rs), Ok(ws)) = (f[5].parse::<u64>(), f[9].parse::<u64>()) else {
            continue;
        };
        any = true;
        r = r.saturating_add(rs.saturating_mul(512));
        w = w.saturating_add(ws.saturating_mul(512));
    }
    any.then_some((r, w))
}

/// `some avg10` of a /proc/pressure file: percent of the last 10 s in which at least one task
/// was stalled waiting for this resource.
pub fn parse_psi(text: &str) -> Option<f64> {
    let line = text.lines().find(|l| l.starts_with("some "))?;
    let v = line
        .split_whitespace()
        .find_map(|f| f.strip_prefix("avg10="))?
        .parse::<f64>()
        .ok()?;
    (v.is_finite() && v >= 0.0).then_some(v.min(100.0))
}

/// The CPU temperature in °C out of `(sensor type, milli-degrees)` pairs: the CPU package
/// sensors first, then any other sensor that names a CPU. Readings outside 1..150 °C are noise
/// (some boards report 0 or -274 for a missing sensor).
pub fn pick_temp(zones: &[(String, f64)]) -> Option<f64> {
    const PREFER: [&str; 7] = [
        "x86_pkg_temp",
        "cpu-thermal",
        "cpu_thermal",
        "coretemp",
        "k10temp",
        "soc_thermal",
        "tcpu",
    ];
    let ok = |t: f64| (1.0..150.0).contains(&t);
    for want in PREFER {
        if let Some((_, m)) = zones
            .iter()
            .find(|(n, m)| n.to_ascii_lowercase().starts_with(want) && ok(m / 1000.0))
        {
            return Some(m / 1000.0);
        }
    }
    None
}

/// Reads the sensors from /sys (thermal zones, then hwmon chips).
pub fn read_temp() -> Option<f64> {
    let mut zones: Vec<(String, f64)> = Vec::new();
    for (dir, name_file, val_file) in [
        ("/sys/class/thermal", "type", "temp"),
        ("/sys/class/hwmon", "name", "temp1_input"),
    ] {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let (Ok(n), Ok(v)) = (
                std::fs::read_to_string(p.join(name_file)),
                std::fs::read_to_string(p.join(val_file)),
            ) else {
                continue;
            };
            if let Ok(m) = v.trim().parse::<f64>() {
                zones.push((n.trim().to_string(), m));
            }
        }
    }
    pick_temp(&zones)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loadavg_first_field() {
        assert_eq!(parse_loadavg("0.14 0.40 0.69 1/528 4014687\n"), Some(0.14));
        assert_eq!(parse_loadavg(""), None);
        assert_eq!(parse_loadavg("x 1 2"), None);
        assert_eq!(parse_loadavg("-1 1 2"), None);
    }

    #[test]
    fn meminfo_splits_cache_and_swap() {
        let t = "MemTotal: 1000 kB\nMemFree: 10 kB\nMemAvailable: 400 kB\nBuffers: 50 kB\nCached: 250 kB\nSwapCached: 5 kB\nSwapTotal: 200 kB\nSwapFree: 150 kB\n";
        let m = parse_meminfo(t).unwrap();
        assert_eq!(
            (m.total, m.avail, m.cache),
            (1000 * 1024, 400 * 1024, 300 * 1024)
        );
        assert_eq!(m.used(), 600 * 1024);
        assert_eq!(m.swap_pct(), Some(25.0));
        assert!((m.cache_pct() - 30.0).abs() < 1e-9);
        // `SwapCached` must not be read as `Cached`, and no swap means no swap percent
        let t = "MemTotal: 100 kB\nMemAvailable: 50 kB\nSwapCached: 9 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n";
        let m = parse_meminfo(t).unwrap();
        assert_eq!((m.cache, m.swap_pct()), (0, None));
        assert!(parse_meminfo("MemTotal: 1 kB\n").is_none());
    }

    #[test]
    fn diskstats_counts_whole_disks_once() {
        let t = "\
 259 0 nvme0n1 100 0 1000 0 50 0 400 0 0 0 0\n\
 259 1 nvme0n1p1 90 0 900 0 40 0 300 0 0 0 0\n\
   8 0 sda 10 0 20 0 5 0 30 0 0 0 0\n\
   8 1 sda1 10 0 20 0 5 0 30 0 0 0 0\n\
   7 0 loop0 1 0 8 0 0 0 0 0 0 0 0\n\
 252 0 dm-0 1 0 8 0 0 0 0 0 0 0 0\n\
   9 0 md0 1 0 8 0 0 0 0 0 0 0 0\n\
 179 0 mmcblk0 4 0 40 0 2 0 20 0 0 0 0\n\
 179 1 mmcblk0p1 4 0 40 0 2 0 20 0 0 0 0\n";
        // sectors: read 1000 + 20 + 40, written 400 + 30 + 20, times 512
        assert_eq!(parse_diskstats(t), Some((1060 * 512, 450 * 512)));
        assert_eq!(
            parse_diskstats("   7 0 loop0 1 0 8 0 0 0 0 0 0 0 0\n"),
            None
        );
        assert_eq!(parse_diskstats(""), None);
    }

    #[test]
    fn whole_disk_names() {
        for yes in [
            "sda", "sdab", "vda", "xvda", "nvme0n1", "nvme12n3", "mmcblk0",
        ] {
            assert!(is_whole_disk(yes), "{yes}");
        }
        for no in [
            "sda1",
            "vda2",
            "nvme0n1p1",
            "mmcblk0p2",
            "loop0",
            "dm-0",
            "md0",
            "sr0",
            "ram0",
            "nvme0",
            "sd",
            "",
        ] {
            assert!(!is_whole_disk(no), "{no}");
        }
    }

    #[test]
    fn psi_reads_some_avg10() {
        let t = "some avg10=1.50 avg60=0.40 avg300=0.10 total=123\nfull avg10=9.00 avg60=0.00 avg300=0.00 total=1\n";
        assert_eq!(parse_psi(t), Some(1.5));
        assert_eq!(parse_psi("full avg10=9.00 avg60=0 avg300=0 total=1"), None);
        assert_eq!(parse_psi("some avg60=1 avg300=0"), None);
        assert_eq!(parse_psi(""), None);
    }

    #[test]
    fn temperature_prefers_the_cpu_package() {
        let z = |v: &[(&str, f64)]| {
            v.iter()
                .map(|(n, t)| (n.to_string(), *t))
                .collect::<Vec<_>>()
        };
        let intel = z(&[
            ("acpitz", 41000.0),
            ("INT3400 Thermal", 20000.0),
            ("TCPU", 42000.0),
            ("x86_pkg_temp", 43000.0),
        ]);
        assert_eq!(pick_temp(&intel), Some(43.0));
        assert_eq!(pick_temp(&z(&[("cpu-thermal", 51234.0)])), Some(51.234));
        assert_eq!(
            pick_temp(&z(&[("k10temp", 61000.0), ("nvme", 30000.0)])),
            Some(61.0)
        );
        // only unrelated sensors, or an obviously bogus reading: nothing to show
        assert_eq!(pick_temp(&z(&[("acpitz", 41000.0)])), None);
        assert_eq!(pick_temp(&z(&[("x86_pkg_temp", 0.0)])), None);
        assert_eq!(
            pick_temp(&z(&[("x86_pkg_temp", -274000.0), ("cpu-thermal", 40000.0)])),
            Some(40.0)
        );
        assert_eq!(pick_temp(&[]), None);
    }
}
