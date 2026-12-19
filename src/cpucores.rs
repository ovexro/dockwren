//! The Overview's CPU card: one meter per thread, grouped by physical core.
//!
//! Thread numbers alone say little ("0, 1, 2 ..."), so the threads are grouped by the core they
//! belong to, and on hybrid Intel CPUs the cores are named P-core (performance) or E-core
//! (efficiency). The layout comes from /sys; where it is missing (virtual machines, some ARM
//! boards) every thread is simply its own "Core N".

use std::collections::{BTreeMap, BTreeSet};

/// "0-7,9" as thread numbers (the format of /sys/devices/.../cpus). Garbage gives an empty list.
pub fn parse_cpulist(text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for part in text.trim().split(',').filter(|p| !p.is_empty()) {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (Ok(a), Ok(b)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) else {
            return Vec::new();
        };
        // A sanity cap: no machine has this many threads, a corrupt range must not eat memory.
        if b < a || b >= 4096 {
            return Vec::new();
        }
        out.extend(a..=b);
    }
    out
}

/// Which physical core each thread belongs to, and which cores are efficiency cores.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Topology {
    /// thread -> (package, core id)
    core_of: BTreeMap<usize, (u32, u32)>,
    efficiency: BTreeSet<usize>,
    hybrid: bool,
}

impl Topology {
    /// Reads the layout through `read` (path -> file text, empty when unreadable).
    pub fn from_sys(read: &dyn Fn(&str) -> String) -> Self {
        let efficiency: BTreeSet<usize> = parse_cpulist(&read("/sys/devices/cpu_atom/cpus"))
            .into_iter()
            .collect();
        let performance = parse_cpulist(&read("/sys/devices/cpu_core/cpus"));
        let id = |i: usize, file: &str| -> Option<u32> {
            read(&format!("/sys/devices/system/cpu/cpu{i}/topology/{file}"))
                .trim()
                .parse()
                .ok()
        };
        let core_of = parse_cpulist(&read("/sys/devices/system/cpu/possible"))
            .into_iter()
            .filter_map(|i| Some((i, (id(i, "physical_package_id")?, id(i, "core_id")?))))
            .collect();
        Self {
            core_of,
            hybrid: !efficiency.is_empty() && !performance.is_empty(),
            efficiency,
        }
    }

    pub fn load() -> Self {
        Self::from_sys(&|p| std::fs::read_to_string(p).unwrap_or_default())
    }
}

pub struct ThreadBar {
    pub index: usize,
    pub label: String,
    /// 0..=100
    pub width: f64,
    pub level: &'static str,
}

pub struct CoreGroup {
    pub name: String,
    pub threads: Vec<ThreadBar>,
}

pub struct CpuCard {
    /// "4 performance + 4 efficiency cores · 12 threads"
    pub title: String,
    /// "average 9% · busiest 51%"
    pub summary: String,
    pub groups: Vec<CoreGroup>,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The card for the latest per-thread readings `(thread, busy %)`; `None` before the second sample.
pub fn card(topo: &Topology, cores: &[(usize, f64)]) -> Option<CpuCard> {
    if cores.is_empty() {
        return None;
    }
    // Threads of one core together; a thread with no known core is its own.
    let mut by_core: BTreeMap<(u32, u32), Vec<(usize, f64)>> = BTreeMap::new();
    for &(i, pct) in cores {
        let key = topo
            .core_of
            .get(&i)
            .copied()
            .unwrap_or((u32::MAX, i as u32));
        by_core.entry(key).or_default().push((i, pct));
    }
    let mut cores_sorted: Vec<Vec<(usize, f64)>> = by_core.into_values().collect();
    cores_sorted.sort_by_key(|g| g[0].0);
    let (mut p, mut e, mut plain) = (0, 0, 0);
    let groups: Vec<CoreGroup> = cores_sorted
        .into_iter()
        .map(|g| {
            let name = if !topo.hybrid {
                plain += 1;
                format!("Core {plain}")
            } else if topo.efficiency.contains(&g[0].0) {
                e += 1;
                format!("E-core {e}")
            } else {
                p += 1;
                format!("P-core {p}")
            };
            let threads = g
                .into_iter()
                .map(|(index, pct)| ThreadBar {
                    index,
                    label: format!("{pct:.0}%"),
                    width: pct.clamp(0.0, 100.0),
                    level: super::metrics::level(pct),
                })
                .collect();
            CoreGroup { name, threads }
        })
        .collect();
    let n = cores.len();
    let avg = cores.iter().map(|c| c.1).sum::<f64>() / n as f64;
    let max = cores.iter().map(|c| c.1).fold(0.0, f64::max);
    let kinds = if topo.hybrid {
        format!("{p} performance + {e} efficiency cores")
    } else {
        plural(plain, "core", "cores")
    };
    Some(CpuCard {
        title: format!("{kinds} · {}", plural(n, "thread", "threads")),
        summary: format!("average {avg:.0}% · busiest {max:.0}%"),
        groups,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpulists() {
        assert_eq!(parse_cpulist("0-3,8\n"), vec![0, 1, 2, 3, 8]);
        assert_eq!(parse_cpulist("5"), vec![5]);
        assert!(parse_cpulist("").is_empty());
        assert!(parse_cpulist("3-1").is_empty());
        assert!(parse_cpulist("a-b").is_empty());
        assert!(parse_cpulist("0-999999999").is_empty());
    }

    /// i5-13420H shape: 4 hyper-threaded P-cores (threads 0-7) and 4 E-cores (8-11).
    fn hybrid_files(p: &str) -> String {
        let cpu = |i: usize, file: &str| {
            (p == format!("/sys/devices/system/cpu/cpu{i}/topology/{file}")).then_some(i)
        };
        for i in 0..12 {
            if cpu(i, "physical_package_id").is_some() {
                return "0".into();
            }
            if cpu(i, "core_id").is_some() {
                return if i < 8 {
                    (i / 2 * 4).to_string()
                } else {
                    (20 + i - 8).to_string()
                };
            }
        }
        match p {
            "/sys/devices/system/cpu/possible" => "0-11".into(),
            "/sys/devices/cpu_core/cpus" => "0-7".into(),
            "/sys/devices/cpu_atom/cpus" => "8-11".into(),
            _ => String::new(),
        }
    }

    #[test]
    fn hybrid_cpu_is_grouped_and_named() {
        let topo = Topology::from_sys(&hybrid_files);
        let cores: Vec<(usize, f64)> = (0..12).map(|i| (i, i as f64 * 5.0)).collect();
        let c = card(&topo, &cores).unwrap();
        assert_eq!(c.title, "4 performance + 4 efficiency cores · 12 threads");
        assert_eq!(c.summary, "average 28% · busiest 55%");
        let names: Vec<&str> = c.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "P-core 1", "P-core 2", "P-core 3", "P-core 4", "E-core 1", "E-core 2", "E-core 3",
                "E-core 4"
            ]
        );
        let first: Vec<usize> = c.groups[0].threads.iter().map(|t| t.index).collect();
        assert_eq!(first, [0, 1]);
        assert_eq!(c.groups[4].threads.len(), 1);
        assert_eq!(c.groups[7].threads[0].label, "55%");
    }

    #[test]
    fn unknown_layout_gives_plain_cores() {
        let topo = Topology::from_sys(&|_| String::new());
        let c = card(&topo, &[(0, 10.0), (1, 90.0)]).unwrap();
        assert_eq!(c.title, "2 cores · 2 threads");
        assert_eq!(c.groups[1].name, "Core 2");
        assert_eq!(c.groups[1].threads[0].level, "hot");
        assert!(card(&topo, &[]).is_none());
        let one = card(&topo, &[(0, 0.0)]).unwrap();
        assert_eq!(one.title, "1 core · 1 thread");
    }
}
