//! Host and container metrics for the Overview graphs.
//!
//! A background task samples /proc every 10 s and keeps about 24 h in memory (no database, lost on
//! restart). The page draws plain inline SVG lines; the parsers below are pure and unit-tested.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::docker::{ContainerUsage, DockerClient};
use crate::hostdetail;

const INTERVAL_SECS: u64 = 10;
const KEEP_SAMPLES: usize = 24 * 3600 / INTERVAL_SECS as usize;
/// Long-term history: one averaged point per 5 minutes, kept 30 days, persisted to disk.
const LONG_EVERY: u64 = 30; // ticks (= 5 minutes)
const LONG_SECS: u64 = LONG_EVERY * INTERVAL_SECS;
const KEEP_LONG: usize = 30 * 24 * 3600 / LONG_SECS as usize;
const DISK_EVERY: u64 = LONG_EVERY; // disk space moves slowly: checked every 5 minutes
const KEEP_DISK: usize = KEEP_LONG;
const LOG_FILE: &str = "metrics.log";
/// A disk this full is flagged in the UI.
pub const DISK_WARN_PCT: f64 = 85.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sample {
    pub t: u64,
    pub cpu: f64, // percent of the whole machine
    pub mem: f64, // percent used
    pub rx: f64,  // bytes per second
    pub tx: f64,
    // Readings for the Resources page. `None` = this machine does not offer it, or the sample is
    // from before it was recorded (older history lines have none of them).
    pub load: Option<f64>,    // 1-minute load average
    pub swap: Option<f64>,    // percent of swap in use
    pub cache: Option<f64>,   // page cache + buffers, percent of memory
    pub io_r: Option<f64>,    // disk bytes read per second
    pub io_w: Option<f64>,    // disk bytes written per second
    pub psi_cpu: Option<f64>, // percent of time some task waited for CPU
    pub psi_mem: Option<f64>,
    pub psi_io: Option<f64>,
    pub temp: Option<f64>, // CPU temperature, degrees C
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiskSeries {
    pub label: String,
    fs: String,
    pub total: u64,
    pub used: u64,
    pub pct: VecDeque<(u64, f64)>,
}

/// One container's history: (time, cpu %, memory bytes). `short` is 10 s resolution for 24 h,
/// `long` is 5-minute averages for 30 days (persisted).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ContainerSeries {
    pub short: VecDeque<(u64, f64, f64)>,
    pub long: VecDeque<(u64, f64, f64)>,
}

#[derive(Debug, Default)]
pub struct Metrics {
    pub per: BTreeMap<String, ContainerSeries>,
    pub samples: VecDeque<Sample>,
    /// 5-minute averages, up to 30 days (also persisted).
    pub long: VecDeque<Sample>,
    pub mem_total: u64,
    pub mem_used: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub disks: Vec<DiskSeries>,
    pub containers: Vec<ContainerUsage>,
    /// Busy percent of each CPU thread over the last sample (for the Overview bars).
    pub cores: Vec<(usize, f64)>,
    /// Which thread belongs to which core (read once at start).
    pub topology: crate::cpucores::Topology,
}

/// Fit window for the disk forecast, and the history it needs before it says anything.
const FORECAST_WINDOW_SECS: u64 = 7 * 24 * 3600;
pub const FORECAST_SHOW_SECS: u64 = 24 * 3600;
pub const FORECAST_ALERT_SECS: u64 = 3 * 24 * 3600;

impl DiskSeries {
    /// Days until this disk is 100 % full if the last week's trend continues (least-squares
    /// line through the newest 7 days). `None` while there is less than `min_span` seconds of
    /// history, or when usage is flat or falling. Snapshot pruning makes usage jump around, so a
    /// short history is not trusted for alerts.
    pub fn days_until_full(&self, min_span: u64) -> Option<f64> {
        let &(t_end, last) = self.pct.back()?;
        let from = t_end.saturating_sub(FORECAST_WINDOW_SECS);
        let pts: Vec<(f64, f64)> = self
            .pct
            .iter()
            .filter(|(t, _)| *t >= from)
            .map(|&(t, p)| ((t - from) as f64 / 86400.0, p))
            .collect();
        let first_t = self.pct.iter().find(|(t, _)| *t >= from)?.0;
        if pts.len() < 2 || t_end - first_t < min_span {
            return None;
        }
        let n = pts.len() as f64;
        let (sx, sy) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
        let (mx, my) = (sx / n, sy / n);
        let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
        let sxy: f64 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
        if sxx <= 0.0 {
            return None;
        }
        let slope = sxy / sxx; // percentage points per day
        // Below 0.05 points/day it would take years; not worth a line on the page.
        (slope > 0.05).then(|| ((100.0 - last) / slope).max(0.0))
    }

    #[cfg(test)]
    pub fn for_test(label: &str, total: u64, used: u64, pct: f64) -> Self {
        Self {
            label: label.into(),
            fs: label.into(),
            total,
            used,
            pct: VecDeque::from([(0, pct)]),
        }
    }
}

pub type Shared = Arc<Mutex<Metrics>>;

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// ---- parsers (pure) ----

/// (busy, total) jiffies from the numbers after the `cpu`/`cpuN` label of a /proc/stat line.
fn jiffies<'a>(fields: impl Iterator<Item = &'a str>) -> Option<(u64, u64)> {
    let v: Vec<u64> = fields
        .take(8)
        .map(|x| x.parse().ok())
        .collect::<Option<_>>()?;
    if v.len() < 8 {
        return None;
    }
    let total: u64 = v.iter().sum();
    let idle = v[3] + v[4];
    Some((total - idle, total))
}

/// First line of /proc/stat: (busy, total) jiffies.
pub fn parse_cpu(text: &str) -> Option<(u64, u64)> {
    let mut f = text.lines().next()?.split_whitespace();
    if f.next()? != "cpu" {
        return None;
    }
    jiffies(f)
}

/// Per-thread `cpuN` lines of /proc/stat: (thread, busy, total) jiffies each, in order.
pub fn parse_cpu_cores(text: &str) -> Vec<(usize, u64, u64)> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let index: usize = f.next()?.strip_prefix("cpu")?.parse().ok()?;
            let (busy, total) = jiffies(f)?;
            Some((index, busy, total))
        })
        .collect()
}

fn skip_iface(name: &str) -> bool {
    name == "lo"
        || name.starts_with("docker")
        || name.starts_with("br-")
        || name.starts_with("veth")
}

/// /proc/net/dev: total (rx, tx) bytes over physical-ish interfaces.
pub fn parse_net_dev(text: &str) -> (u64, u64) {
    let (mut rx, mut tx) = (0u64, 0u64);
    for line in text.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if skip_iface(name.trim()) {
            continue;
        }
        let f: Vec<&str> = rest.split_whitespace().collect();
        if f.len() < 9 {
            continue;
        }
        rx += f[0].parse().unwrap_or(0);
        tx += f[8].parse().unwrap_or(0);
    }
    (rx, tx)
}

/// `df -P -k PATH` output: (filesystem, total bytes, used bytes). Total is used+available, like df's Use%.
pub fn parse_df(text: &str) -> Option<(String, u64, u64)> {
    let line = text.lines().nth(1)?;
    let f: Vec<&str> = line.split_whitespace().collect();
    if f.len() < 6 {
        return None;
    }
    let used: u64 = f[2].parse().ok()?;
    let avail: u64 = f[3].parse().ok()?;
    Some((f[0].to_string(), (used + avail) * 1024, used * 1024))
}

// ---- persistence ----

/// `-` stands for "no reading".
fn opt_field(v: Option<f64>) -> String {
    v.map_or("-".into(), |v| format!("{v:.2}"))
}

/// The extra readings of an `S` line, in file order.
fn extras(s: &Sample) -> [Option<f64>; 9] {
    [
        s.load, s.swap, s.cache, s.io_r, s.io_w, s.psi_cpu, s.psi_mem, s.psi_io, s.temp,
    ]
}

fn sample_line(s: &Sample) -> String {
    let more: String = extras(s)
        .iter()
        .map(|v| format!("\t{}", opt_field(*v)))
        .collect();
    format!(
        "S\t{}\t{:.2}\t{:.2}\t{:.1}\t{:.1}{more}\n",
        s.t, s.cpu, s.mem, s.rx, s.tx
    )
}

fn disk_line(d: &DiskSeries, t: u64, pct: f64) -> String {
    format!(
        "D\t{t}\t{}\t{}\t{}\t{}\t{pct:.2}\n",
        d.label, d.fs, d.total, d.used
    )
}

fn container_line(name: &str, p: (u64, f64, f64)) -> String {
    format!("C\t{}\t{name}\t{:.2}\t{:.0}\n", p.0, p.1, p.2)
}

/// Rebuilds the long-term history from log text, dropping anything older than 30 days.
pub fn load_log(text: &str, now: u64) -> Metrics {
    let cutoff = now.saturating_sub(30 * 24 * 3600);
    let mut m = Metrics::default();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let Some(t) = f
            .get(1)
            .and_then(|x| x.parse::<u64>().ok())
            .filter(|t| *t >= cutoff)
        else {
            continue;
        };
        match (f[0], f.len()) {
            // 6 fields: written before the Resources readings existed; 15: with them
            ("S", 6 | 15) => {
                let n: Vec<Option<f64>> = f[2..6].iter().map(|x| x.parse().ok()).collect();
                if let [Some(cpu), Some(mem), Some(rx), Some(tx)] = n[..] {
                    let x: Vec<Option<f64>> = (6..15)
                        .map(|i| f.get(i).and_then(|v| v.parse().ok()))
                        .collect();
                    m.long.push_back(Sample {
                        t,
                        cpu,
                        mem,
                        rx,
                        tx,
                        load: x[0],
                        swap: x[1],
                        cache: x[2],
                        io_r: x[3],
                        io_w: x[4],
                        psi_cpu: x[5],
                        psi_mem: x[6],
                        psi_io: x[7],
                        temp: x[8],
                    });
                }
            }
            ("D", 7) => {
                let (Ok(total), Ok(used), Ok(pct)) = (f[4].parse(), f[5].parse(), f[6].parse())
                else {
                    continue;
                };
                let i = match m.disks.iter().position(|d| d.fs == f[3]) {
                    Some(i) => i,
                    None => {
                        m.disks.push(DiskSeries {
                            label: f[2].into(),
                            fs: f[3].into(),
                            total,
                            used,
                            pct: VecDeque::new(),
                        });
                        m.disks.len() - 1
                    }
                };
                let d = &mut m.disks[i];
                (d.total, d.used) = (total, used);
                d.pct.push_back((t, pct));
            }
            ("C", 5) => {
                if let (Ok(cpu), Ok(mem)) = (f[3].parse::<f64>(), f[4].parse::<f64>()) {
                    m.per
                        .entry(f[2].to_string())
                        .or_default()
                        .long
                        .push_back((t, cpu, mem));
                }
            }
            _ => {}
        }
    }
    for c in m.per.values_mut() {
        while c.long.len() > KEEP_LONG {
            c.long.pop_front();
        }
    }
    while m.long.len() > KEEP_LONG {
        m.long.pop_front();
    }
    for d in &mut m.disks {
        while d.pct.len() > KEEP_DISK {
            d.pct.pop_front();
        }
    }
    m
}

/// Writes the compacted history back (startup) so the file never grows beyond ~30 days.
fn compact_log(path: &std::path::Path, m: &Metrics) {
    let mut out = String::new();
    for s in &m.long {
        out.push_str(&sample_line(s));
    }
    for d in &m.disks {
        for (t, pct) in &d.pct {
            out.push_str(&disk_line(d, *t, *pct));
        }
    }
    for (name, c) in &m.per {
        for p in &c.long {
            out.push_str(&container_line(name, *p));
        }
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, out).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn append_log(path: &std::path::Path, text: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = f.write_all(text.as_bytes());
    }
}

// ---- sampling ----

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

async fn df(path: &str) -> Option<(String, u64, u64)> {
    let out = tokio::process::Command::new("df")
        .args(["-P", "-k", path])
        .output()
        .await
        .ok()?;
    parse_df(&String::from_utf8_lossy(&out.stdout))
}

async fn sample_disks(shared: &Shared, paths: &[String], t: u64, log: &std::path::Path) {
    for path in paths {
        let Some((fs, total, used)) = df(path).await else {
            continue;
        };
        let pct = if total == 0 {
            0.0
        } else {
            used as f64 / total as f64 * 100.0
        };
        let mut m = shared.lock().unwrap();
        // Several paths on one filesystem are shown once.
        let slot = match m.disks.iter().position(|d| d.fs == fs) {
            Some(i) => i,
            None => {
                m.disks.push(DiskSeries {
                    label: path.clone(),
                    fs,
                    total,
                    used,
                    pct: VecDeque::new(),
                });
                m.disks.len() - 1
            }
        };
        let d = &mut m.disks[slot];
        d.total = total;
        d.used = used;
        d.pct.push_back((t, pct));
        if d.pct.len() > KEEP_DISK {
            d.pct.pop_front();
        }
        let line = disk_line(d, t, pct);
        drop(m);
        append_log(log, &line);
    }
}

/// Mean of samples, stamped with the newest time.
pub fn average<'a>(it: impl Iterator<Item = &'a Sample>) -> Sample {
    let v: Vec<&Sample> = it.collect();
    let n = v.len().max(1) as f64;
    let sum = |f: fn(&Sample) -> f64| v.iter().map(|s| f(s)).sum::<f64>() / n;
    // Mean of the readings that exist; none at all stays none.
    let opt = |f: fn(&Sample) -> Option<f64>| {
        let got: Vec<f64> = v.iter().filter_map(|s| f(s)).collect();
        (!got.is_empty()).then(|| got.iter().sum::<f64>() / got.len() as f64)
    };
    Sample {
        t: v.iter().map(|s| s.t).max().unwrap_or(0),
        cpu: sum(|s| s.cpu),
        mem: sum(|s| s.mem),
        rx: sum(|s| s.rx),
        tx: sum(|s| s.tx),
        load: opt(|s| s.load),
        swap: opt(|s| s.swap),
        cache: opt(|s| s.cache),
        io_r: opt(|s| s.io_r),
        io_w: opt(|s| s.io_w),
        psi_cpu: opt(|s| s.psi_cpu),
        psi_mem: opt(|s| s.psi_mem),
        psi_io: opt(|s| s.psi_io),
        temp: opt(|s| s.temp),
    }
}

/// Adds one Docker stats reading to the per-container histories. Every `LONG_EVERY`th reading
/// (`long`) also stores a 5-minute average; returns the log lines to persist. Series with no data
/// for 30 days are dropped.
pub fn record_containers(
    m: &mut Metrics,
    list: &[ContainerUsage],
    t: u64,
    long: bool,
) -> Vec<String> {
    let mut lines = Vec::new();
    for u in list {
        let c = m.per.entry(u.name.clone()).or_default();
        c.short.push_back((t, u.cpu_pct, u.mem_bytes as f64));
        if c.short.len() > KEEP_SAMPLES {
            c.short.pop_front();
        }
        if long {
            let n = c.short.len().min(LONG_EVERY as usize);
            let recent = c.short.iter().rev().take(n);
            let (cpu, mem) = recent.fold((0.0, 0.0), |a, p| (a.0 + p.1, a.1 + p.2));
            let avg = (t, cpu / n as f64, mem / n as f64);
            c.long.push_back(avg);
            if c.long.len() > KEEP_LONG {
                c.long.pop_front();
            }
            lines.push(container_line(&u.name, avg));
        }
    }
    let cutoff = t.saturating_sub(30 * 24 * 3600);
    m.per.retain(|_, c| {
        c.short
            .back()
            .into_iter()
            .chain(c.long.back())
            .any(|p| p.0 >= cutoff)
    });
    lines
}

/// Previous reading: cpu (busy, total), net (rx, tx), disk bytes (read, written), time.
type Prev = ((u64, u64), (u64, u64), Option<(u64, u64)>, u64);

/// Starts the sampler; `disk_paths` are the directories whose filesystems are tracked.
pub fn spawn(
    shared: Shared,
    docker: DockerClient,
    disk_paths: Vec<String>,
    data_dir: std::path::PathBuf,
) {
    let log = data_dir.join(LOG_FILE);
    {
        let mut m = shared.lock().unwrap();
        let loaded = load_log(&read(&log.to_string_lossy()), now_unix());
        compact_log(&log, &loaded);
        m.long = loaded.long;
        m.disks = loaded.disks;
        m.per = loaded.per;
        m.topology = crate::cpucores::Topology::load();
    }
    let usage = shared.clone();
    let usage_log = log.clone();
    tokio::spawn(async move {
        let log = usage_log;
        let mut n = 0u64;
        loop {
            if let Ok(list) = docker.usage().await {
                n += 1;
                let lines = {
                    let mut m = usage.lock().unwrap();
                    let lines =
                        record_containers(&mut m, &list, now_unix(), n.is_multiple_of(LONG_EVERY));
                    m.containers = list;
                    lines
                };
                if !lines.is_empty() {
                    append_log(&log, &lines.concat());
                }
            }
            tokio::time::sleep(Duration::from_secs(INTERVAL_SECS)).await;
        }
    });
    tokio::spawn(async move {
        let mut prev: Option<Prev> = None;
        let mut prev_cores: Vec<(usize, u64, u64)> = Vec::new();
        let mut tick = 0u64;
        let mut interval = tokio::time::interval(Duration::from_secs(INTERVAL_SECS));
        loop {
            interval.tick().await;
            let t = now_unix();
            if tick.is_multiple_of(DISK_EVERY) {
                sample_disks(&shared, &disk_paths, t, &log).await;
            }
            tick += 1;
            let stat = read("/proc/stat");
            let (Some(cpu), Some(mem)) = (
                parse_cpu(&stat),
                hostdetail::parse_meminfo(&read("/proc/meminfo")),
            ) else {
                continue;
            };
            let net = parse_net_dev(&read("/proc/net/dev"));
            let io = hostdetail::parse_diskstats(&read("/proc/diskstats"));
            let cores = parse_cpu_cores(&stat);
            if let Some((pc, pn, pio, pt)) = prev {
                let dt = t.saturating_sub(pt).max(1) as f64;
                let dtotal = cpu.1.saturating_sub(pc.1);
                let cpu_pct = if dtotal == 0 {
                    0.0
                } else {
                    cpu.0.saturating_sub(pc.0) as f64 / dtotal as f64 * 100.0
                };
                let used = mem.used();
                let rate = |now: u64, then: u64| now.saturating_sub(then) as f64 / dt;
                let io_rate = io.zip(pio);
                let s = Sample {
                    t,
                    cpu: cpu_pct,
                    mem: used as f64 / mem.total.max(1) as f64 * 100.0,
                    rx: rate(net.0, pn.0),
                    tx: rate(net.1, pn.1),
                    load: hostdetail::parse_loadavg(&read("/proc/loadavg")),
                    swap: mem.swap_pct(),
                    cache: Some(mem.cache_pct()),
                    io_r: io_rate.map(|(n, p)| rate(n.0, p.0)),
                    io_w: io_rate.map(|(n, p)| rate(n.1, p.1)),
                    psi_cpu: hostdetail::parse_psi(&read("/proc/pressure/cpu")),
                    psi_mem: hostdetail::parse_psi(&read("/proc/pressure/memory")),
                    psi_io: hostdetail::parse_psi(&read("/proc/pressure/io")),
                    temp: hostdetail::read_temp(),
                };
                let mut m = shared.lock().unwrap();
                m.mem_total = mem.total;
                m.mem_used = used;
                m.swap_total = mem.swap_total;
                m.swap_used = mem.swap_used();
                m.cores = core_percents(&prev_cores, &cores);
                m.samples.push_back(s);
                if m.samples.len() > KEEP_SAMPLES {
                    m.samples.pop_front();
                }
                if tick.is_multiple_of(LONG_EVERY) && m.samples.len() >= LONG_EVERY as usize {
                    let avg = average(m.samples.iter().rev().take(LONG_EVERY as usize));
                    m.long.push_back(avg);
                    if m.long.len() > KEEP_LONG {
                        m.long.pop_front();
                    }
                    let line = sample_line(&avg);
                    drop(m);
                    append_log(&log, &line);
                }
            }
            prev = Some((cpu, net, io, t));
            prev_cores = cores;
        }
    });
}

/// Busy percent of each thread between two readings of `parse_cpu_cores`; empty when the set of
/// threads changed (hot-plug) or there is no earlier reading.
pub fn core_percents(prev: &[(usize, u64, u64)], now: &[(usize, u64, u64)]) -> Vec<(usize, f64)> {
    if prev.len() != now.len() || prev.iter().zip(now).any(|(p, n)| p.0 != n.0) {
        return Vec::new();
    }
    prev.iter()
        .zip(now)
        .map(|(p, n)| {
            let total = n.2.saturating_sub(p.2);
            let pct = if total == 0 {
                0.0
            } else {
                n.1.saturating_sub(p.1) as f64 / total as f64 * 100.0
            };
            (n.0, pct)
        })
        .collect()
}

// ---- drawing ----

pub const W: f64 = 240.0;
pub const H: f64 = 60.0;
const MAX_POINTS: usize = 240;
/// Window of the sparklines in the Overview tiles.
const SPARK_SECS: u64 = 3600;

/// Averages `(t, v)` points into at most `MAX_POINTS` buckets.
pub fn downsample(points: &[(u64, f64)]) -> Vec<(u64, f64)> {
    if points.len() <= MAX_POINTS {
        return points.to_vec();
    }
    let size = points.len().div_ceil(MAX_POINTS);
    points
        .chunks(size)
        .map(|c| {
            (
                c[c.len() / 2].0,
                c.iter().map(|p| p.1).sum::<f64>() / c.len() as f64,
            )
        })
        .collect()
}

/// The points inside the window, thinned to at most `MAX_POINTS`.
fn window(points: &[(u64, f64)], start: u64) -> Vec<(u64, f64)> {
    downsample(points)
        .into_iter()
        .filter(|(t, _)| *t >= start)
        .collect()
}

/// SVG `points`: x runs from `t0` to `end`, y runs 0..`max` bottom to top. A single point becomes a
/// flat line.
fn draw(pts: &[(u64, f64)], t0: u64, end: u64, max: f64) -> String {
    if pts.is_empty() {
        return String::new();
    }
    let span = end.saturating_sub(t0).max(1) as f64;
    let y = |v: f64| H - (v / max).clamp(0.0, 1.0) * H;
    if let [(_, v)] = pts[..] {
        return format!("0.0,{0:.1} {W:.1},{0:.1}", y(v));
    }
    pts.iter()
        .map(|(t, v)| format!("{:.1},{:.1}", (t - t0) as f64 / span * W, y(*v)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// SVG `points` attribute: x follows time from the first point inside the window to `end` (so a
/// short history fills the chart), y runs 0..`max` bottom to top. A single point becomes a flat line.
pub fn polyline(points: &[(u64, f64)], start: u64, end: u64, max: f64) -> String {
    let pts = window(points, start);
    match pts.first() {
        Some(first) => draw(&pts, first.0, end, max),
        None => String::new(),
    }
}

pub fn fmt_bytes(b: f64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let (mut v, mut i) = (b, 0);
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{v:.0} B")
    } else {
        format!("{v:.1} {}", units[i])
    }
}

/// Smallest 1, 2, 5 x 10^n at or above `v`, never below `floor`.
pub fn nice_ceil(v: f64, floor: f64) -> f64 {
    let v = v.max(floor);
    let p = 10f64.powf(v.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .iter()
        .map(|m| m * p)
        .find(|c| *c >= v)
        .unwrap_or(10.0 * p)
}

/// Smallest "nice" ceiling (1, 2, 5 x 10^n) at or above `v`, never below 1 KB/s.
pub fn nice_max(v: f64) -> f64 {
    nice_ceil(v, 1024.0)
}

/// Smallest 1, 2, 5 x 10^n percent ceiling at or above `v`, never below 5.
pub fn nice_pct(v: f64) -> f64 {
    nice_ceil(v, 5.0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn cpu_label_is_short_and_handles_arm() {
        let x86 = "processor\t: 0\nmodel name\t: 13th Gen Intel(R) Core(TM) i5-13420H\nprocessor\t: 1\nmodel name\t: 13th Gen Intel(R) Core(TM) i5-13420H\n";
        assert_eq!(cpu_label(x86), "13th Gen Intel Core i5-13420H · 2 threads");
        let old = "processor : 0\nmodel name : Intel(R) Xeon(R) CPU E5-2680 v4 @ 2.40GHz\n";
        assert_eq!(cpu_label(old), "Intel Xeon E5-2680 v4 · 1 thread");
        let arm = "processor : 0\nprocessor : 1\nModel : Raspberry Pi 5 Model B Rev 1.0\n";
        assert_eq!(cpu_label(arm), "Raspberry Pi 5 Model B Rev 1.0 · 2 threads");
        assert_eq!(cpu_label(""), "");
    }

    use super::*;

    #[test]
    fn parses_proc_stat() {
        let text = "cpu  100 0 50 800 40 5 5 0 0 0\ncpu0 1 2 3 4 5 6 7 8 9 10\n";
        // total = 100+0+50+800+40+5+5+0 = 1000, idle = 840
        assert_eq!(parse_cpu(text), Some((160, 1000)));
        assert_eq!(parse_cpu("intr 1 2 3"), None);
        assert_eq!(parse_cpu("cpu  1 2 3"), None);
    }

    #[test]
    fn net_dev_skips_loopback_and_docker() {
        let text = "Inter-|   Receive                                                |  Transmit\n \
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    \
lo: 999 1 0 0 0 0 0 0 999 1 0 0 0 0 0 0\n  \
eno1: 1000 5 0 0 0 0 0 0 2000 6 0 0 0 0 0 0\n\
docker0: 777 1 0 0 0 0 0 0 777 1 0 0 0 0 0 0\n\
veth12ab: 555 1 0 0 0 0 0 0 555 1 0 0 0 0 0 0\n\
tailscale0: 10 1 0 0 0 0 0 0 20 1 0 0 0 0 0 0\n";
        assert_eq!(parse_net_dev(text), (1010, 2020));
    }

    #[test]
    fn parses_df() {
        let text = "Filesystem     1024-blocks     Used Available Capacity Mounted on\n/dev/sda2         1000000   400000    500000      45% /\n";
        assert_eq!(
            parse_df(text),
            Some(("/dev/sda2".into(), 900_000 * 1024, 400_000 * 1024))
        );
        assert_eq!(parse_df("Filesystem\n"), None);
    }

    #[test]
    fn polyline_maps_time_and_value() {
        let pts = [(100, 0.0), (150, 50.0), (200, 100.0)];
        assert_eq!(
            polyline(&pts, 100, 200, 100.0),
            "0.0,60.0 120.0,30.0 240.0,0.0"
        );
        // points before the window are dropped, values above max are clamped
        assert_eq!(
            polyline(&[(50, 5.0), (200, 500.0)], 100, 200, 100.0),
            "0.0,0.0 240.0,0.0"
        );
        // short history stretches over the chart
        assert_eq!(
            polyline(&[(190, 0.0), (200, 100.0)], 0, 200, 100.0),
            "0.0,60.0 240.0,0.0"
        );
        assert_eq!(polyline(&[], 0, 10, 1.0), "");
    }

    #[test]
    fn downsample_caps_points_and_averages() {
        let pts: Vec<(u64, f64)> = (0..960)
            .map(|i| (i, if i % 2 == 0 { 0.0 } else { 10.0 }))
            .collect();
        let d = downsample(&pts);
        assert!(d.len() <= MAX_POINTS);
        assert!(d.iter().all(|p| (p.1 - 5.0).abs() < 0.01));
        assert_eq!(downsample(&pts[..10]).len(), 10);
    }

    #[test]
    fn formats_bytes_and_scales() {
        assert_eq!(fmt_bytes(512.0), "512 B");
        assert_eq!(fmt_bytes(1536.0), "1.5 KB");
        assert_eq!(fmt_bytes(3.0 * 1024.0 * 1024.0 * 1024.0), "3.0 GB");
        assert_eq!(nice_max(0.0), 2000.0);
        assert_eq!(nice_max(3000.0), 5000.0);
        assert_eq!(nice_max(120_000.0), 200_000.0);
    }
}

// ---- page ----

use askama::Template;
use axum::{
    extract::{Query, State},
    response::Html,
};

/// One line of a chart. `points` and `area` are SVG `points` in the chart's 240 x 60 box.
#[derive(Default)]
pub struct Line {
    pub points: String,
    /// The same line closed along the bottom: the filled area under the first line of a chart.
    pub area: String,
    pub dashed: bool,
    /// Legend text; empty for a chart with a single line.
    pub name: String,
    /// "l1", "l2", "l3": which colour the line gets (see `.chart .l2`).
    pub class: &'static str,
}

/// What the numbers of a chart mean: how its top label is written, and how the hover script
/// formats a value (`key` is the same word in `static/chart.js`).
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Unit {
    #[default]
    Percent,
    Bytes,
    BytesPerSec,
    Plain,
    Celsius,
}

impl Unit {
    pub fn key(self) -> &'static str {
        match self {
            Unit::Percent => "pct",
            Unit::Bytes => "bytes",
            Unit::BytesPerSec => "bps",
            Unit::Plain => "num",
            Unit::Celsius => "deg",
        }
    }

    pub fn fmt(self, v: f64) -> String {
        match self {
            Unit::Percent => format!("{v:.0}%"),
            Unit::Bytes => fmt_bytes(v),
            Unit::BytesPerSec => format!("{}/s", fmt_bytes(v)),
            Unit::Plain => format!("{v}"),
            Unit::Celsius => format!("{v:.0} \u{b0}C"),
        }
    }
}

#[derive(Default)]
pub struct Chart {
    pub title: String,
    /// The big number: the latest value.
    pub now: String,
    /// One line under it: what the number is made of.
    pub note: String,
    /// Label at the top of the plot (the value the top edge stands for).
    pub ymax: String,
    /// Hover: what the numbers are, the top edge value, and the time of the left and right edge.
    pub unit: &'static str,
    pub max: f64,
    pub t0: u64,
    pub t1: u64,
    /// Under the plot: left, middle and right edge in words ("1 h ago", "now").
    pub x_labels: [String; 3],
    pub lines: Vec<Line>,
}

/// A named series to draw.
pub struct Series {
    pub name: &'static str,
    pub pts: Vec<(u64, f64)>,
    pub dashed: bool,
}

impl Series {
    pub fn new(name: &'static str, pts: Vec<(u64, f64)>) -> Self {
        Self {
            name,
            pts,
            dashed: false,
        }
    }
    pub fn dashed(mut self) -> Self {
        self.dashed = true;
        self
    }
}

/// "45 min ago", "5 h ago", "12 days ago": how far back an edge of the plot is.
pub fn ago(secs: u64) -> String {
    if secs < 60 {
        "now".into()
    } else if secs < 90 * 60 {
        format!("{} min ago", (secs as f64 / 60.0).round())
    } else if secs < 48 * 3600 {
        format!("{} h ago", (secs as f64 / 3600.0).round())
    } else {
        format!("{} days ago", (secs as f64 / 86400.0).round())
    }
}

/// Builds a chart. All lines share one time axis that starts at the oldest point inside the window
/// (a short history fills the chart) and ends at `end`; `max` is the value of the top edge.
#[allow(clippy::too_many_arguments)]
pub fn make_chart(
    title: &str,
    now: String,
    note: String,
    unit: Unit,
    max: f64,
    start: u64,
    end: u64,
    series: Vec<Series>,
) -> Chart {
    let prepared: Vec<Vec<(u64, f64)>> = series.iter().map(|s| window(&s.pts, start)).collect();
    let t0 = prepared
        .iter()
        .filter_map(|p| p.first().map(|f| f.0))
        .min()
        .unwrap_or(end);
    let many = series.len() > 1;
    let lines = series
        .iter()
        .zip(&prepared)
        .enumerate()
        .map(|(i, (s, pts))| {
            let points = draw(pts, t0, end, max);
            // closed straight down from the last point, which is not at the right edge when the
            // newest reading is a few seconds old
            let area = match points.rsplit(' ').next().and_then(|p| p.split(',').next()) {
                Some(last_x) if i == 0 => format!("{points} {last_x},{H:.1} 0.0,{H:.1}"),
                _ => String::new(),
            };
            Line {
                points,
                area,
                dashed: s.dashed,
                name: if many {
                    s.name.to_string()
                } else {
                    String::new()
                },
                class: ["l1", "l2", "l3"][i.min(2)],
            }
        })
        .collect();
    let span = end.saturating_sub(t0);
    Chart {
        title: title.to_string(),
        now,
        note,
        ymax: unit.fmt(max),
        unit: unit.key(),
        max,
        t0,
        t1: end,
        x_labels: [ago(span), ago(span / 2), "now".into()],
        lines,
    }
}

#[derive(serde::Deserialize)]
pub struct RangeQuery {
    pub range: Option<String>,
    /// Set by the page's own 10 s refresh; absent on first load and when a range is picked.
    pub live: Option<String>,
}

/// (query value, label, window in seconds)
pub const RANGES: [(&str, &str, u64); 4] = [
    ("1h", "1 h", 3600),
    ("24h", "24 h", 86400),
    ("7d", "7 days", 7 * 86400),
    ("30d", "30 days", 30 * 86400),
];

/// One tile of the Overview page: a headline number linking to its detail page.
pub struct Tile {
    pub title: &'static str,
    pub value: String,
    pub detail: String,
    pub warn: bool,
    /// SVG `points` of the last hour (empty = no sparkline for this tile).
    pub spark: String,
}

/// CPU, memory, network and the fullest disk, from the latest sample.
pub fn tiles(m: &Metrics) -> Vec<Tile> {
    let Some(s) = m.samples.back() else {
        return Vec::new();
    };
    // Last hour of the host samples as a sparkline under the number.
    let from = s.t.saturating_sub(SPARK_SECS);
    let recent: Vec<&Sample> = m.samples.iter().filter(|x| x.t >= from).collect();
    let spark = |f: fn(&Sample) -> f64, top: f64| {
        let pts: Vec<(u64, f64)> = recent.iter().map(|x| (x.t, f(x))).collect();
        polyline(&pts, from, s.t, top)
    };
    let cpu_top = nice_pct(recent.iter().map(|x| x.cpu).fold(0.0, f64::max));
    let net_top = nice_max(recent.iter().map(|x| x.rx.max(x.tx)).fold(0.0, f64::max));
    let mut out = vec![
        Tile {
            title: "CPU",
            value: format!("{:.0}%", s.cpu),
            detail: "now".into(),
            warn: false,
            spark: spark(|x| x.cpu, cpu_top),
        },
        Tile {
            title: "Memory",
            value: format!("{:.0}%", s.mem),
            detail: format!(
                "{} of {}",
                fmt_bytes(m.mem_used as f64),
                fmt_bytes(m.mem_total as f64)
            ),
            warn: false,
            spark: spark(|x| x.mem, 100.0),
        },
        Tile {
            title: "Network",
            value: format!("{}/s", fmt_bytes(s.rx)),
            detail: format!("in, out {}/s", fmt_bytes(s.tx)),
            warn: false,
            spark: spark(|x| x.rx, net_top),
        },
    ];
    let worst = m
        .disks
        .iter()
        .filter(|d| d.total > 0)
        .map(|d| (d, d.used as f64 / d.total as f64 * 100.0))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((d, pct)) = worst {
        let days = d.days_until_full(FORECAST_SHOW_SECS).filter(|x| *x < 60.0);
        let mut detail = format!(
            "{} · {} free",
            d.label,
            fmt_bytes((d.total - d.used) as f64)
        );
        if let Some(x) = days {
            detail.push_str(&format!(" · full in ~{} days", x.round().max(1.0)));
        }
        out.push(Tile {
            title: "Disk",
            value: format!("{pct:.0}%"),
            detail,
            warn: pct >= DISK_WARN_PCT || days.is_some_and(|x| x < 14.0),
            spark: String::new(),
        });
    }
    out
}

/// The load-average tile: 1-minute figure, with the 5- and 15-minute ones as detail.
fn load_tile(text: &str) -> Option<Tile> {
    let f: Vec<&str> = text.split_whitespace().take(3).collect();
    if f.len() < 3 || f.iter().any(|x| x.parse::<f64>().is_err()) {
        return None;
    }
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    Some(Tile {
        title: "Load",
        value: f[0].to_string(),
        detail: format!("5 min {}, 15 min {} · {cores} cores", f[1], f[2]),
        warn: false,
        spark: String::new(),
    })
}

#[derive(Template)]
#[template(path = "overview.html")]
pub struct OverviewTemplate {
    pub tiles: Vec<Tile>,
    pub apps: usize,
    pub running: usize,
    pub total: usize,
    pub warnings: Vec<String>,
    pub docker_error: Option<String>,
    /// Critical alerts: the only notifications shown above the graphs.
    pub critical: Vec<crate::notify::Alert>,
    /// The other open alerts, shown at the bottom.
    pub alerts: Vec<crate::notify::Alert>,
    /// Labelled facts about this server (host, OS, uptime, version, last backup).
    pub facts: Vec<Fact>,
    /// Running containers, busiest first (see `sort`), at most `PROC_ROWS`.
    pub procs: Vec<ProcRow>,
    /// Running containers that did not fit in `procs`.
    pub more: usize,
    pub sort: &'static str,
    pub sorts: [(&'static str, &'static str); 3],
}

/// How many containers the Overview table lists.
const PROC_ROWS: usize = 10;

pub struct ProcRow {
    /// Full container name (tooltip) and the short name shown (see `docker::short_label`).
    pub name: String,
    pub label: String,
    pub cpu: String,
    pub cpu_width: f64,
    pub cpu_level: &'static str,
    pub mem: String,
    pub mem_width: f64,
    pub mem_level: &'static str,
}

/// Meter colour class for a percentage: "", "mid" from 60 %, "hot" from 85 %.
pub(crate) fn level(pct: f64) -> &'static str {
    if pct >= 85.0 {
        "hot"
    } else if pct >= 60.0 {
        "mid"
    } else {
        ""
    }
}

/// The table's columns and their sort keys: (key, label), in column order.
pub const SORTS: [(&str, &str); 3] = [("name", "Name"), ("cpu", "CPU"), ("mem", "Memory")];
/// The sort used when none (or an unknown one) is asked for: busiest first.
const DEFAULT_SORT: &str = "cpu";

/// Maps a `?sort=` value to a known key (anything else = the default).
pub fn sort_key(q: Option<&str>) -> &'static str {
    SORTS
        .iter()
        .find(|s| Some(s.0) == q)
        .map_or(DEFAULT_SORT, |s| s.0)
}

fn proc_rows(m: &Metrics, sort: &str) -> (Vec<ProcRow>, usize) {
    let mut list: Vec<&ContainerUsage> = m.containers.iter().collect();
    match sort {
        "mem" => list.sort_by_key(|c| std::cmp::Reverse(c.mem_bytes)),
        // by what the table shows, not by the long container name behind it
        "name" => list.sort_by_key(|c| c.label()),
        _ => list.sort_by(|a, b| b.cpu_pct.total_cmp(&a.cpu_pct)),
    }
    let more = list.len().saturating_sub(PROC_ROWS);
    let rows = list
        .into_iter()
        .take(PROC_ROWS)
        .map(|c| {
            // Before the first host sample mem_total is 0: no share to show yet (dividing by 1 filled every bar red).
            let mem_pct = if m.mem_total == 0 {
                0.0
            } else {
                c.mem_bytes as f64 / m.mem_total as f64 * 100.0
            };
            ProcRow {
                name: c.name.clone(),
                label: c.label(),
                cpu: if c.cpu_pct < 10.0 {
                    format!("{:.1}%", c.cpu_pct)
                } else {
                    format!("{:.0}%", c.cpu_pct)
                },
                // A bar is a share of ONE core; a container using more fills it.
                cpu_width: c.cpu_pct.clamp(0.0, 100.0),
                cpu_level: level(c.cpu_pct),
                mem: fmt_bytes(c.mem_bytes as f64),
                mem_width: mem_pct.clamp(0.0, 100.0),
                mem_level: level(mem_pct),
            }
        })
        .collect();
    (rows, more)
}

/// Seconds as a short span: "5m", "3h 20m", "13d 2h".
/// How old a cached value is: ("5h 3m ago", true when older than `stale_after` seconds).
/// Used wherever the panel shows a result that was computed earlier, so it never reads as live.
pub fn age_note(then: u64, now: u64, stale_after: u64) -> (String, bool) {
    let age = now.saturating_sub(then);
    (since(then, now), age > stale_after)
}

/// A past moment as the panel says it everywhere: "32m ago".
pub fn since(then: u64, now: u64) -> String {
    format!("{} ago", short_span(now.saturating_sub(then)))
}

pub fn short_span(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    match (d, h) {
        (0, 0) => format!("{m}m"),
        (0, _) => format!("{h}h {m}m"),
        _ => format!("{d}d {h}h"),
    }
}

/// One labelled fact on the Overview. `icon` is 24x24 stroke-icon path data.
pub struct Fact {
    pub icon: &'static str,
    pub label: &'static str,
    pub value: String,
    pub link: Option<&'static str>,
}

const ICON_SERVER: &str = "M2 4h20v6H2z M2 14h20v6H2z M6 7h.01 M6 17h.01";
const ICON_OS: &str = "M4 4h16v12H4z M8 20h8 M12 16v4";
const ICON_CLOCK: &str = "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z M12 7v5l3 2";
const ICON_CPU: &str =
    "M6 6h12v12H6z M9 9h6v6H9z M9 2v4 M15 2v4 M9 18v4 M15 18v4 M2 9h4 M2 15h4 M18 9h4 M18 15h4";
const ICON_KERNEL: &str = "M8 6l-6 6 6 6 M16 6l6 6-6 6";
const ICON_TAG: &str =
    "M20.6 13.4l-7.2 7.2a2 2 0 0 1-2.8 0L3 13V3h10l7.6 7.6a2 2 0 0 1 0 2.8z M7.5 7.5h.01";
pub const ICON_BACKUP: &str = "M21 8v13H3V8 M1 3h22v5H1z M10 12h4";

/// "13th Gen Intel Core i5-13420H · 12 threads" from /proc/cpuinfo (x86 `model name`, ARM boards
/// `Model`); empty when neither is there.
fn cpu_label(cpuinfo: &str) -> String {
    let field = |key: &str| {
        cpuinfo.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == key && !v.trim().is_empty()).then(|| v.trim().to_string())
        })
    };
    let Some(raw) = field("model name").or_else(|| field("Model")) else {
        return String::new();
    };
    let clean = raw
        .replace("(R)", "")
        .replace("(TM)", "")
        .split(" @ ")
        .next()
        .unwrap_or("")
        .replace(" CPU", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let threads = cpuinfo
        .lines()
        .filter(|l| {
            l.split_once(':')
                .is_some_and(|(k, _)| k.trim() == "processor")
        })
        .count();
    match threads {
        0 => clean,
        1 => format!("{clean} · 1 thread"),
        n => format!("{clean} · {n} threads"),
    }
}

/// Identity facts of this server for the Overview; unknown ones are left out.
pub fn host_facts() -> Vec<Fact> {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let name = read("/proc/sys/kernel/hostname").trim().to_string();
    let os = read("/etc/os-release")
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .map(|v| v.trim_matches('"').to_string())
        .unwrap_or_default();
    let up = read("/proc/uptime")
        .split_whitespace()
        .next()
        .and_then(|v| v.parse::<f64>().ok())
        .map(|v| short_span(v as u64))
        .unwrap_or_default();
    let ver = format!("v{}", env!("CARGO_PKG_VERSION"));
    [
        (ICON_SERVER, "Hostname", name),
        (ICON_OS, "OS", os),
        (
            ICON_KERNEL,
            "Kernel",
            read("/proc/sys/kernel/osrelease").trim().to_string(),
        ),
        (ICON_CPU, "CPU", cpu_label(&read("/proc/cpuinfo"))),
        (ICON_CLOCK, "Uptime", up),
        (ICON_TAG, "Dockwren", ver),
    ]
    .into_iter()
    .filter(|f| !f.2.is_empty())
    .map(|(icon, label, value)| Fact {
        icon,
        label,
        value,
        link: None,
    })
    .collect()
}

pub fn overview(
    m: &Metrics,
    containers: Result<&[(String, String, String)], String>,
    sort: &str,
) -> OverviewTemplate {
    let sort = sort_key(Some(sort));
    let (procs, more) = proc_rows(m, sort);
    let mut tiles = tiles(m);
    if !tiles.is_empty()
        && let Some(t) = load_tile(&read("/proc/loadavg"))
    {
        let at = tiles.len().min(3);
        tiles.insert(at, t);
    }
    let mut warnings: Vec<String> = tiles
        .iter()
        .filter(|t| t.warn)
        .map(|t| format!("{} is almost full ({}, {})", t.title, t.value, t.detail))
        .collect();
    let (mut running, mut total, mut docker_error) = (0, 0, None);
    match containers {
        Ok(list) => {
            total = list.len();
            for (name, state, status) in list {
                if state == "running" {
                    running += 1;
                }
                if status.contains("unhealthy") {
                    warnings.push(format!("{name} is unhealthy"));
                }
            }
        }
        Err(e) => docker_error = Some(format!("Docker is not reachable: {e}")),
    }
    OverviewTemplate {
        tiles,
        apps: 0,
        running,
        total,
        warnings,
        docker_error,
        critical: Vec::new(),
        alerts: Vec::new(),
        facts: Vec::new(),
        procs,
        more,
        sort,
        sorts: SORTS,
    }
}

#[derive(Template)]
#[template(path = "container_graphs.html")]
struct ContainerGraphsTemplate {
    name: String,
    range: &'static str,
    ranges: Vec<(&'static str, &'static str)>,
    charts: Vec<Chart>,
}

fn build_container(m: &Metrics, name: &str, now: u64, range: &str) -> ContainerGraphsTemplate {
    let (key, _, window) = *RANGES.iter().find(|r| r.0 == range).unwrap_or(&RANGES[0]);
    let start = now.saturating_sub(window);
    let hist = m
        .per
        .get(name)
        .map(|p| if window > 86400 { &p.long } else { &p.short });
    let pts: Vec<&(u64, f64, f64)> = hist
        .into_iter()
        .flatten()
        .filter(|p| p.0 >= start)
        .collect();
    let cpu: Vec<(u64, f64)> = pts.iter().map(|p| (p.0, p.1)).collect();
    let mem: Vec<(u64, f64)> = pts.iter().map(|p| (p.0, p.2)).collect();
    let cpu_top = nice_pct(cpu.iter().map(|p| p.1).fold(0.0, f64::max));
    let mem_top = nice_max(mem.iter().map(|p| p.1).fold(0.0, f64::max));
    let usage = m.containers.iter().find(|c| c.name == name);
    ContainerGraphsTemplate {
        name: name.to_string(),
        range: key,
        ranges: RANGES.iter().map(|r| (r.0, r.1)).collect(),
        charts: vec![
            make_chart(
                "CPU",
                usage.map_or("\u{2013}".into(), |c| format!("{:.1}%", c.cpu_pct)),
                String::new(),
                Unit::Percent,
                cpu_top,
                start,
                now,
                vec![Series::new("CPU", cpu)],
            ),
            make_chart(
                "Memory",
                usage.map_or("\u{2013}".into(), |c| fmt_bytes(c.mem_bytes as f64)),
                String::new(),
                Unit::Bytes,
                mem_top,
                start,
                now,
                vec![Series::new("Memory", mem)],
            ),
        ],
    }
}

pub async fn container_graphs(
    State(shared): State<Shared>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Query(q): Query<RangeQuery>,
) -> Html<String> {
    let page = build_container(
        &shared.lock().unwrap(),
        &name,
        now_unix(),
        q.range.as_deref().unwrap_or("1h"),
    );
    Html(page.render().expect("container graphs template renders"))
}

#[cfg(test)]
mod forecast_tests {
    use super::*;

    fn series(points: &[(u64, f64)]) -> DiskSeries {
        let mut d = DiskSeries::for_test("/", 100, 50, 50.0);
        d.pct = points.iter().copied().collect();
        d
    }

    #[test]
    fn linear_growth_gives_days_left() {
        // 1 point per day, from 50 % to 56 % over 6 days: 44 points left = 44 days.
        let pts: Vec<_> = (0..=6).map(|i| (i * 86400, 50.0 + i as f64)).collect();
        let d = series(&pts).days_until_full(FORECAST_ALERT_SECS).unwrap();
        assert!((d - 44.0).abs() < 0.5, "{d}");
    }

    #[test]
    fn short_flat_or_falling_history_says_nothing() {
        let short = series(&[(0, 50.0), (3600, 51.0)]);
        assert!(short.days_until_full(FORECAST_SHOW_SECS).is_none());
        let flat: Vec<_> = (0..=6).map(|i| (i * 86400, 50.0)).collect();
        assert!(series(&flat).days_until_full(FORECAST_ALERT_SECS).is_none());
        let down: Vec<_> = (0..=6).map(|i| (i * 86400, 60.0 - i as f64)).collect();
        assert!(series(&down).days_until_full(FORECAST_ALERT_SECS).is_none());
        assert!(series(&[]).days_until_full(0).is_none());
    }

    #[test]
    fn only_the_last_week_counts() {
        // Fast growth long ago, flat since: no forecast.
        let mut pts: Vec<_> = (0..10)
            .map(|i| (i * 86400, 10.0 + i as f64 * 5.0))
            .collect();
        pts.extend((10..=20).map(|i| (i * 86400, 55.0)));
        assert!(series(&pts).days_until_full(FORECAST_ALERT_SECS).is_none());
    }
}

#[cfg(test)]
mod page_tests {
    use super::*;

    #[test]
    fn overview_shows_tiles_and_warnings() {
        let mut m = Metrics::default();
        assert!(overview(&m, Ok(&[]), "cpu").tiles.is_empty());
        m.samples.push_back(Sample {
            t: 1,
            cpu: 12.0,
            mem: 40.0,
            rx: 10.0,
            tx: 5.0,
            ..Sample::default()
        });
        m.disks.push(DiskSeries {
            label: "/".into(),
            fs: "x".into(),
            total: 100 << 30,
            used: 90 << 30,
            pct: VecDeque::new(),
        });
        let list = [
            (
                "a".to_string(),
                "running".to_string(),
                "Up 1 hour (unhealthy)".to_string(),
            ),
            ("b".to_string(), "exited".to_string(), "Exited".to_string()),
        ];
        let o = overview(&m, Ok(&list), "cpu");
        let load = usize::from(load_tile(&read("/proc/loadavg")).is_some());
        assert_eq!((o.tiles.len(), o.running, o.total), (4 + load, 1, 2));
        assert!(load_tile("0.52 0.40 0.31 1/300 123\n").is_some_and(|t| t.value == "0.52"));
        assert!(load_tile("garbage").is_none());
        assert_eq!(o.warnings.len(), 2);
        let html = o.render().unwrap();
        assert!(html.contains("12%") && html.contains("a is unhealthy"));
        assert!(
            overview(&m, Err("boom".into()), "cpu")
                .render()
                .unwrap()
                .contains("boom")
        );
    }

    #[test]
    fn per_thread_cpu_and_container_table() {
        let stat = "cpu  10 0 10 100 0 0 0 0 0 0\ncpu0 5 0 5 50 0 0 0 0 0 0\ncpu1 5 0 5 50 0 0 0 0 0 0\nintr 1\n";
        let a = parse_cpu_cores(stat);
        assert_eq!(a, vec![(0, 10, 60), (1, 10, 60)]);
        let b = parse_cpu_cores("cpu0 15 0 5 70 0 0 0 0\ncpu1 5 0 5 150 0 0 0 0\n");
        let p = core_percents(&a, &b);
        assert_eq!(p.len(), 2);
        assert!((p[0].1 - 100.0 / 3.0).abs() < 1e-9 && p[1] == (1, 0.0));
        // Another thread set (one went offline): no percentages rather than wrong ones.
        let c = parse_cpu_cores("cpu0 15 0 5 70 0 0 0 0\ncpu2 5 0 5 150 0 0 0 0\n");
        assert!(core_percents(&a, &c).is_empty());
        assert!(core_percents(&a, &b[..1]).is_empty());
        assert!(parse_cpu_cores("cpu 1 2 3 4 5 6 7 8\ncpuX 1 2 3 4 5 6 7 8\n").is_empty());

        assert_eq!(sort_key(Some("mem")), "mem");
        assert_eq!(sort_key(Some("bogus")), "cpu");
        assert_eq!(sort_key(None), "cpu");
        let mut m = Metrics {
            mem_total: 1 << 30,
            ..Metrics::default()
        };
        for (n, cpu, mem) in [
            ("b", 5.0, 300u64 << 20),
            ("a", 90.0, 100 << 20),
            ("c", 0.2, 600 << 20),
        ] {
            m.containers.push(ContainerUsage {
                name: n.into(),
                cpu_pct: cpu,
                mem_bytes: mem,
                ..Default::default()
            });
        }
        let names = |s: &str| {
            proc_rows(&m, s)
                .0
                .iter()
                .map(|r| r.name.clone())
                .collect::<String>()
        };
        assert_eq!(names("cpu"), "abc");
        assert_eq!(names("mem"), "cba");
        assert_eq!(names("name"), "abc");
        let (rows, more) = proc_rows(&m, "cpu");
        assert_eq!((rows[0].cpu.as_str(), rows[0].cpu_level), ("90%", "hot"));
        assert_eq!(rows[2].cpu, "0.2%");
        assert_eq!(more, 0);
        let html = overview(&m, Ok(&[]), "mem").render().unwrap();
        assert!(
            html.contains("hx-get=\"/overview?sort=mem\"") && html.contains("Running containers")
        );
        // no host sample yet (mem_total 0): memory bars stay empty and neutral, not full and red
        m.mem_total = 0;
        let (rows, _) = proc_rows(&m, "mem");
        assert!(
            rows.iter()
                .all(|r| r.mem_width == 0.0 && r.mem_level.is_empty())
        );
    }

    #[test]
    fn overview_order_graphs_first_notifications_last() {
        let mut m = Metrics {
            mem_total: 1 << 30,
            cores: vec![(0, 10.0), (1, 20.0)], // present, and still not drawn on the Overview
            ..Metrics::default()
        };
        m.samples.push_back(Sample {
            t: 100,
            cpu: 12.0,
            mem: 40.0,
            rx: 10.0,
            tx: 5.0,
            ..Sample::default()
        });
        m.containers.push(ContainerUsage {
            name: "web".into(),
            cpu_pct: 1.0,
            mem_bytes: 1 << 20,
            ..Default::default()
        });
        let alert = |severity, title: &str| crate::notify::Alert {
            severity,
            label: "Label",
            title: title.into(),
            link: None,
        };
        let mut o = overview(&m, Ok(&[]), "cpu");
        o.facts = vec![Fact {
            icon: ICON_CLOCK,
            label: "Uptime",
            value: "FACT-VALUE".into(),
            link: None,
        }];
        o.critical = vec![alert("critical", "CRIT-TITLE")];
        o.alerts = vec![alert("warning", "WARN-TITLE")];
        let html = o.render().unwrap();
        let at = |s: &str| html.find(s).unwrap_or_else(|| panic!("{s} missing"));
        // A critical alert stays on top; live graphs, then the server facts, containers, the rest.
        assert!(at("CRIT-TITLE") < at("class=\"tiles\""));
        assert!(at("class=\"tiles\"") < at("FACT-VALUE"));
        assert!(at("FACT-VALUE") < at("Running containers"));
        // the per-thread CPU card lives on the Resources page now
        assert!(!html.contains("cpucard"));
        assert!(at("Running containers") < at("Notifications"));
        assert!(at("Notifications") < at("WARN-TITLE"));
        // Only one "All notifications" link when both lists show.
        assert_eq!(html.matches("All notifications").count(), 1);
        o.alerts.clear();
        assert_eq!(o.render().unwrap().matches("All notifications").count(), 1);
    }

    #[test]
    fn short_spans() {
        assert_eq!(short_span(59), "0m");
        assert_eq!(short_span(300), "5m");
        assert_eq!(short_span(3 * 3600 + 20 * 60), "3h 20m");
        assert_eq!(short_span(13 * 86400 + 2 * 3600 + 59), "13d 2h");
    }

    fn sample(t: u64, cpu: f64) -> Sample {
        Sample {
            t,
            cpu,
            mem: 50.0,
            rx: 2000.0,
            tx: 500.0,
            ..Sample::default()
        }
    }

    #[test]
    fn log_round_trips_and_drops_old_or_bad_lines() {
        let now = 100 * 86400;
        let mut m = Metrics::default();
        m.long.push_back(sample(now - 60, 12.5));
        let mut d = DiskSeries {
            label: "/srv data".into(),
            fs: "/dev/x".into(),
            total: 1000,
            used: 900,
            pct: VecDeque::new(),
        };
        d.pct.push_back((now - 30, 90.0));
        let text = format!(
            "{}{}S\t{}\t1\t1\t1\t1\ngarbage\nS\t{}\tx\t1\t1\t1\n",
            sample_line(&m.long[0]),
            disk_line(&d, now - 30, 90.0),
            now - 40 * 86400, // older than 30 days
            now - 10,         // unparsable value
        );
        let back = load_log(&text, now);
        assert_eq!(back.long.len(), 1);
        assert_eq!(back.long[0].cpu, 12.5);
        assert_eq!(back.disks[0].label, "/srv data");
        assert_eq!((back.disks[0].total, back.disks[0].used), (1000, 900));
        assert_eq!(back.disks[0].pct.len(), 1);
    }

    #[test]
    fn log_keeps_the_resources_readings_and_reads_older_lines() {
        let now = 100 * 86400;
        let full = Sample {
            t: now - 60,
            load: Some(1.5),
            swap: Some(2.0),
            cache: Some(30.0),
            io_r: Some(1000.0),
            io_w: Some(2000.0),
            psi_cpu: Some(0.5),
            psi_mem: None,
            psi_io: Some(3.0),
            temp: Some(44.0),
            ..sample(now - 60, 12.5)
        };
        // an older line (6 fields) from before these readings, and one with no sensors
        let old = format!("S\t{}\t10\t20\t30\t40\n", now - 120);
        let bare = sample(now - 30, 5.0);
        let text = format!("{old}{}{}", sample_line(&full), sample_line(&bare));
        let back = load_log(&text, now);
        assert_eq!(back.long.len(), 3);
        assert_eq!(back.long[0].load, None);
        assert_eq!((back.long[0].cpu, back.long[0].tx), (10.0, 40.0));
        assert_eq!(back.long[1], full);
        assert_eq!(back.long[2], bare);
        // a 15-field line with a value that is neither a number nor `-` loses only that reading
        let odd = format!("S\t{}\t1\t1\t1\t1\tx\t-\t-\t-\t-\t-\t-\t-\t7\n", now - 5);
        let back = load_log(&odd, now);
        assert_eq!((back.long[0].load, back.long[0].temp), (None, Some(7.0)));
    }

    #[test]
    fn average_of_readings_skips_missing_ones() {
        let a = Sample {
            load: Some(1.0),
            temp: None,
            ..sample(10, 10.0)
        };
        let b = Sample {
            load: Some(3.0),
            temp: None,
            ..sample(20, 10.0)
        };
        let c = sample(30, 10.0); // no load at all (older sample)
        let avg = average([a, b, c].iter());
        assert_eq!((avg.load, avg.temp), (Some(2.0), None));
    }

    #[test]
    fn container_history_averages_persists_and_prunes() {
        let u = |name: &str, cpu: f64, mem: u64| ContainerUsage {
            name: name.into(),
            cpu_pct: cpu,
            mem_bytes: mem,
            ..Default::default()
        };
        let mut m = Metrics::default();
        let t0 = 100 * 86400;
        assert!(record_containers(&mut m, &[u("a", 10.0, 100)], t0, false).is_empty());
        let lines = record_containers(&mut m, &[u("a", 30.0, 300)], t0 + 10, true);
        assert_eq!(m.per["a"].short.len(), 2);
        assert_eq!(m.per["a"].long[0], (t0 + 10, 20.0, 200.0));
        let back = load_log(&lines.concat(), t0 + 10);
        assert_eq!(back.per["a"].long[0], (t0 + 10, 20.0, 200.0));
        record_containers(&mut m, &[u("b", 1.0, 1)], t0 + 31 * 86400, false);
        assert!(!m.per.contains_key("a") && m.per.contains_key("b"));
    }

    #[test]
    fn nice_pct_rounds_up() {
        assert_eq!(
            (nice_pct(0.0), nice_pct(7.0), nice_pct(130.0)),
            (5.0, 10.0, 200.0)
        );
    }

    #[test]
    fn container_graphs_draw_history() {
        let mut m = Metrics::default();
        m.samples.push_back(sample(1000, 10.0));
        m.containers.push(ContainerUsage {
            name: "web".into(),
            cpu_pct: 2.0,
            mem_bytes: 10 << 20,
            ..Default::default()
        });
        m.per
            .entry("web".into())
            .or_default()
            .short
            .extend([(900, 1.0, 5e6), (1000, 2.0, 1e7)]);
        let html = build_container(&m, "web", 1000, "1h").render().unwrap();
        assert!(html.contains("/containers/web/graphs?range=1h") && html.contains("10.0 MB"));
        assert_eq!(html.matches("<polyline").count(), 2);
    }

    #[test]
    fn average_is_the_mean_stamped_with_the_newest_time() {
        let a = [sample(10, 10.0), sample(30, 30.0), sample(20, 20.0)];
        let avg = average(a.iter());
        assert_eq!((avg.t, avg.cpu, avg.rx), (30, 20.0, 2000.0));
    }

    #[test]
    fn name_sort_follows_the_short_label_shown() {
        let u = |name: &str, group: &str, service: &str| ContainerUsage {
            name: name.into(),
            group: group.into(),
            service: service.into(),
            ..Default::default()
        };
        let mut m = Metrics::default();
        // sorted by long name, "wp · db" would come before "wp"; the table shows labels
        m.containers.push(u("zz-plain", "", "zz-plain"));
        m.containers.push(u("dockwren-wp-db-1", "wp", "db"));
        m.containers.push(u("dockwren-wp-wp-1", "wp", "wp"));
        m.containers.push(u("dockwren-aa-x-1", "aa", "x"));
        let shown: Vec<String> = proc_rows(&m, "name")
            .0
            .into_iter()
            .map(|r| r.label)
            .collect();
        assert_eq!(shown, ["aa · x", "wp", "wp · db", "zz-plain"]);
    }
}
