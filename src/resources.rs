//! The Resources page: what this server has been doing, as charts grouped by what they measure
//! (processor, memory, disk and network, containers). The numbers come from `metrics`; the
//! drawing helpers (`make_chart`, `polyline`) live there too, the container graphs use them.

use askama::Template;
use axum::{
    extract::{Query, State},
    response::Html,
};

use crate::{
    cpucores::CpuCard,
    metrics::{
        Chart, DISK_WARN_PCT, FORECAST_SHOW_SECS, Metrics, RANGES, RangeQuery, Sample, Series,
        Shared, Unit, fmt_bytes, make_chart, nice_ceil, nice_max, nice_pct, now_unix, polyline,
    },
};

/// A group of charts under one heading.
pub struct Section {
    pub title: &'static str,
    pub charts: Vec<Chart>,
    /// The per-thread meters (moved here from the Overview).
    pub cpu: Option<CpuCard>,
    pub tops: Vec<TopList>,
}

/// The few containers that use the most of something, with a small line for each.
pub struct TopList {
    pub title: &'static str,
    pub rows: Vec<TopRow>,
    /// Spans the whole width (the disk list); the container lists sit side by side.
    pub wide: bool,
}

pub struct TopRow {
    /// Full container name (tooltip) and the short name shown.
    pub name: String,
    pub label: String,
    pub value: String,
    pub spark: String,
    /// A second, smaller line under the name.
    pub sub: String,
    pub warn: bool,
}

#[derive(Template)]
#[template(path = "metrics.html")]
struct ResourcesTemplate {
    range: &'static str,
    ranges: Vec<(&'static str, &'static str)>,
    ready: bool,
    fresh: bool,
    sections: Vec<Section>,
}

/// How many containers a top list shows.
const TOP_ROWS: usize = 5;

type Pts = Vec<(u64, f64)>;

fn peak(p: &Pts) -> f64 {
    p.iter().map(|x| x.1).fold(0.0, f64::max)
}

fn mean(p: &Pts) -> f64 {
    p.iter().map(|x| x.1).sum::<f64>() / p.len().max(1) as f64
}

fn last(p: &Pts) -> Option<f64> {
    p.last().map(|x| x.1)
}

/// Percent with one decimal below 10, so a quiet 0.4 % is not shown as 0 %.
fn pct(v: f64) -> String {
    if v < 10.0 {
        format!("{v:.1}%")
    } else {
        format!("{v:.0}%")
    }
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// One row per disk: how full, how it moved over the range, and when it runs out at this pace.
fn disk_list(m: &Metrics, start: u64, now: u64) -> Option<TopList> {
    if m.disks.is_empty() {
        return None;
    }
    let rows = m
        .disks
        .iter()
        .map(|d| {
            let used_pct = if d.total == 0 {
                0.0
            } else {
                d.used as f64 / d.total as f64 * 100.0
            };
            let pts: Pts = d.pct.iter().copied().collect();
            let days = d.days_until_full(FORECAST_SHOW_SECS).filter(|x| *x < 60.0);
            let full = used_pct >= DISK_WARN_PCT;
            let mut sub = format!(
                "{} of {}",
                fmt_bytes(d.used as f64),
                fmt_bytes(d.total as f64)
            );
            if full {
                sub = format!("almost full \u{b7} {sub}");
            }
            if let Some(x) = days {
                sub.push_str(&format!(
                    " \u{b7} full in ~{} days at this pace",
                    x.round().max(1.0)
                ));
            }
            TopRow {
                name: d.label.clone(),
                label: d.label.clone(),
                value: format!("{used_pct:.0}%"),
                spark: polyline(&pts, start, now, 100.0),
                sub,
                warn: full || days.is_some_and(|x| x < 14.0),
            }
        })
        .collect();
    Some(TopList {
        title: "Disk space",
        rows,
        wide: true,
    })
}

fn top_lists(m: &Metrics, start: u64, now: u64, window: u64) -> Vec<TopList> {
    struct Row {
        name: String,
        label: String,
        cpu: Pts,
        mem: Pts,
    }
    let mut rows: Vec<Row> = m
        .per
        .iter()
        .filter_map(|(name, p)| {
            let hist = if window > 86400 { &p.long } else { &p.short };
            let pts: Vec<&(u64, f64, f64)> = hist.iter().filter(|x| x.0 >= start).collect();
            if pts.is_empty() {
                return None;
            }
            let label = m
                .containers
                .iter()
                .find(|c| &c.name == name)
                .map_or_else(|| name.clone(), |c| c.label());
            Some(Row {
                name: name.clone(),
                label,
                cpu: pts.iter().map(|x| (x.0, x.1)).collect(),
                mem: pts.iter().map(|x| (x.0, x.2)).collect(),
            })
        })
        .collect();
    if rows.is_empty() {
        return Vec::new();
    }
    let mut list = |title: &'static str, key: fn(&Row) -> &Pts, unit: Unit, top: fn(f64) -> f64| {
        rows.sort_by(|a, b| mean(key(b)).total_cmp(&mean(key(a))));
        let shown = &rows[..rows.len().min(TOP_ROWS)];
        // One scale for the whole list, so the small lines can be compared with each other.
        let max = top(shown.iter().map(|r| peak(key(r))).fold(0.0, f64::max));
        TopList {
            title,
            rows: shown
                .iter()
                .map(|r| TopRow {
                    name: r.name.clone(),
                    label: r.label.clone(),
                    value: match unit {
                        Unit::Percent => format!("{:.1}%", mean(key(r))),
                        _ => fmt_bytes(mean(key(r))),
                    },
                    spark: polyline(key(r), start, now, max),
                    sub: String::new(),
                    warn: false,
                })
                .collect(),
            wide: false,
        }
    };
    vec![
        list("Most CPU (average)", |r| &r.cpu, Unit::Percent, nice_pct),
        list("Most memory (average)", |r| &r.mem, Unit::Bytes, nice_max),
    ]
}

fn build(m: &Metrics, now: u64, range: &str, fresh: bool) -> ResourcesTemplate {
    let (key, _, window) = *RANGES.iter().find(|r| r.0 == range).unwrap_or(&RANGES[0]);
    let source = if window > 86400 { &m.long } else { &m.samples };
    let start = now.saturating_sub(window);
    let recent: Vec<&Sample> = source.iter().filter(|s| s.t >= start).collect();
    let ser = |f: fn(&Sample) -> Option<f64>| -> Pts {
        recent
            .iter()
            .filter_map(|s| f(s).map(|v| (s.t, v)))
            .collect()
    };
    let ready = !recent.is_empty();
    let chart =
        |title: &str, now_v: String, note: String, unit: Unit, max: f64, series: Vec<Series>| {
            make_chart(title, now_v, note, unit, max, start, now, series)
        };
    let latest = |p: &Pts, f: &dyn Fn(f64) -> String| last(p).map_or("\u{2013}".to_string(), f);

    // Processor
    let mut proc = Vec::new();
    let cpu = ser(|s| Some(s.cpu));
    proc.push(chart(
        "CPU",
        latest(&cpu, &|v| format!("{v:.0}%")),
        format!("average {:.0}% \u{b7} peak {:.0}%", mean(&cpu), peak(&cpu)),
        Unit::Percent,
        nice_pct(peak(&cpu)),
        vec![Series::new("CPU", cpu.clone())],
    ));
    let load = ser(|s| s.load);
    if !load.is_empty() {
        let n = threads();
        proc.push(chart(
            "Load",
            latest(&load, &|v| format!("{v:.2}")),
            format!("1-minute average \u{b7} {n} threads, so {n} means all busy"),
            Unit::Plain,
            nice_ceil(peak(&load), 1.0),
            vec![Series::new("Load", load)],
        ));
    }
    let (pc, pm, pi) = (ser(|s| s.psi_cpu), ser(|s| s.psi_mem), ser(|s| s.psi_io));
    if !(pc.is_empty() && pm.is_empty() && pi.is_empty()) {
        let worst = [&pc, &pm, &pi]
            .iter()
            .filter_map(|p| last(p))
            .fold(0.0, f64::max);
        let top = nice_pct(peak(&pc).max(peak(&pm)).max(peak(&pi)));
        let note = format!(
            "waiting for: CPU {} \u{b7} memory {} \u{b7} disk {}",
            latest(&pc, &|v| pct(v)),
            latest(&pm, &|v| pct(v)),
            latest(&pi, &|v| pct(v))
        );
        proc.push(chart(
            "Pressure",
            pct(worst),
            note,
            Unit::Percent,
            top,
            vec![
                Series::new("CPU", pc),
                Series::new("Memory", pm).dashed(),
                Series::new("Disk", pi).dashed(),
            ],
        ));
    }
    let temp = ser(|s| s.temp);
    if !temp.is_empty() {
        proc.push(chart(
            "Temperature",
            latest(&temp, &|v| format!("{v:.0} \u{b0}C")),
            format!("CPU sensor \u{b7} peak {:.0} \u{b0}C", peak(&temp)),
            Unit::Celsius,
            100.0,
            vec![Series::new("CPU", temp.clone())],
        ));
    }

    // Memory
    let mut mem = Vec::new();
    let used = ser(|s| Some(s.mem));
    let cache = ser(|s| s.cache);
    let cache_bytes = last(&cache).map_or(String::new(), |c| {
        format!(
            " \u{b7} {} cache",
            fmt_bytes(c / 100.0 * m.mem_total as f64)
        )
    });
    mem.push(chart(
        "Memory",
        latest(&used, &|v| format!("{v:.0}%")),
        format!(
            "{} of {} used{cache_bytes}",
            fmt_bytes(m.mem_used as f64),
            fmt_bytes(m.mem_total as f64)
        ),
        Unit::Percent,
        100.0,
        vec![
            Series::new("Used", used),
            Series::new("Cache", cache).dashed(),
        ],
    ));
    let swap = ser(|s| s.swap);
    if m.swap_total > 0 && !swap.is_empty() {
        mem.push(chart(
            "Swap",
            latest(&swap, &pct),
            format!(
                "{} of {} used",
                fmt_bytes(m.swap_used as f64),
                fmt_bytes(m.swap_total as f64)
            ),
            Unit::Percent,
            nice_pct(peak(&swap)),
            vec![Series::new("Swap", swap)],
        ));
    }

    // Disk and network
    let mut io = Vec::new();
    let (rd, wr) = (ser(|s| s.io_r), ser(|s| s.io_w));
    if !rd.is_empty() {
        let (r, w) = (last(&rd).unwrap_or(0.0), last(&wr).unwrap_or(0.0));
        io.push(chart(
            "Disk activity",
            format!("{}/s", fmt_bytes(r + w)),
            format!("read {}/s \u{b7} write {}/s", fmt_bytes(r), fmt_bytes(w)),
            Unit::BytesPerSec,
            nice_max(peak(&rd).max(peak(&wr))),
            vec![Series::new("Read", rd), Series::new("Write", wr).dashed()],
        ));
    }
    let (rx, tx) = (ser(|s| Some(s.rx)), ser(|s| Some(s.tx)));
    io.push(chart(
        "Network",
        latest(&rx, &|v| format!("{}/s", fmt_bytes(v))),
        format!(
            "in \u{b7} out {}",
            latest(&tx, &|v| format!("{}/s", fmt_bytes(v)))
        ),
        Unit::BytesPerSec,
        nice_max(peak(&rx).max(peak(&tx))),
        vec![Series::new("In", rx), Series::new("Out", tx).dashed()],
    ));

    let mut sections = vec![
        Section {
            title: "Processor",
            charts: proc,
            cpu: crate::cpucores::card(&m.topology, &m.cores),
            tops: Vec::new(),
        },
        Section {
            title: "Memory",
            charts: mem,
            cpu: None,
            tops: Vec::new(),
        },
        Section {
            title: "Disk and network",
            charts: io,
            cpu: None,
            tops: disk_list(m, start, now).into_iter().collect(),
        },
    ];
    let tops = top_lists(m, start, now, window);
    if !tops.is_empty() {
        sections.push(Section {
            title: "Containers",
            charts: Vec::new(),
            cpu: None,
            tops,
        });
    }
    ResourcesTemplate {
        range: key,
        ranges: RANGES.iter().map(|r| (r.0, r.1)).collect(),
        ready,
        fresh,
        sections,
    }
}

pub async fn page(State(shared): State<Shared>, Query(q): Query<RangeQuery>) -> Html<String> {
    let page = build(
        &shared.lock().unwrap(),
        now_unix(),
        q.range.as_deref().unwrap_or("1h"),
        q.live.is_none(),
    );
    Html(page.render().expect("resources template renders"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{docker::ContainerUsage, metrics::DiskSeries};
    use std::collections::VecDeque;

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

    fn render(m: &Metrics, now: u64, range: &str) -> String {
        build(m, now, range, false).render().unwrap()
    }

    #[test]
    fn empty_history_says_collecting() {
        let html = render(&Metrics::default(), 1000, "1h");
        assert!(html.contains("Collecting the first samples"));
        assert!(!html.contains("<svg"));
    }

    #[test]
    fn renders_lines_and_warns_on_full_disk() {
        let mut m = Metrics {
            mem_total: 8 << 30,
            mem_used: 4 << 30,
            ..Default::default()
        };
        m.samples.extend([sample(900, 10.0), sample(1000, 30.0)]);
        m.disks
            .push(DiskSeries::for_test("/data", 100 << 30, 90 << 30, 90.0));
        m.disks[0].pct = VecDeque::from([(900, 90.0), (1000, 90.0)]);
        m.containers.push(ContainerUsage {
            name: "web<1>".into(),
            cpu_pct: 1.5,
            mem_bytes: 50 << 20,
            ..Default::default()
        });
        let html = render(&m, 1000, "1h");
        assert!(html.contains("<polyline class=\"l1\"") && html.contains("30%"));
        assert!(html.contains("<li class=\"warn\">") && html.contains("almost full"));
        assert!(html.contains("range=1h") && !html.contains("web&#60;1&#62;"));
        assert!(render(&m, 1000, "24h").contains("range=24h"));
    }

    #[test]
    fn long_ranges_use_the_persisted_history() {
        let mut m = Metrics::default();
        m.long.extend([sample(1000, 20.0), sample(300_000, 40.0)]);
        let html = render(&m, 300_000, "7d");
        assert!(html.contains("range=7d") && html.contains("40%"));
        assert!(render(&m, 300_000, "1h").contains("Collecting"));
    }

    #[test]
    fn charts_without_a_reading_are_left_out() {
        let mut m = Metrics::default();
        m.samples.extend([sample(900, 10.0), sample(1000, 30.0)]);
        let html = render(&m, 1000, "1h");
        for gone in ["Load", "Pressure", "Temperature", "Swap", "Disk activity"] {
            assert!(!html.contains(&format!("<strong>{gone}")), "{gone}");
        }
        assert!(html.contains("<strong>CPU</strong>") && html.contains("<strong>Network</strong>"));
        // the readings appear once the samples carry them
        let mut full = sample(1000, 30.0);
        full.load = Some(1.25);
        full.swap = Some(3.0);
        full.io_r = Some((1 << 20) as f64);
        full.io_w = Some((2 << 20) as f64);
        full.psi_io = Some(4.0);
        full.temp = Some(55.0);
        m.samples.push_back(full);
        m.swap_total = 4 << 30;
        m.swap_used = 1 << 28;
        let html = render(&m, 1000, "1h");
        for here in ["Load", "Pressure", "Temperature", "Swap", "Disk activity"] {
            assert!(html.contains(&format!("<strong>{here}")), "{here}");
        }
        assert!(html.contains("1.25") && html.contains("55 \u{b0}C") && html.contains("3.0 MB/s"));
        // no swap configured: no swap chart even when a reading slipped in
        m.swap_total = 0;
        assert!(!render(&m, 1000, "1h").contains("<strong>Swap"));
    }

    #[test]
    fn charts_carry_what_the_hover_script_needs() {
        let mut m = Metrics::default();
        m.samples.extend([sample(400, 10.0), sample(1000, 30.0)]);
        let html = render(&m, 1000, "1h");
        // time of the left and right edge, top value, unit, and words under the plot
        assert!(html.contains("data-t0=\"400\"") && html.contains("data-t1=\"1000\""));
        assert!(html.contains("data-unit=\"pct\"") && html.contains("data-max=\""));
        assert!(html.contains("10 min ago") && html.contains(">now<"));
    }

    #[test]
    fn lines_of_one_chart_share_the_time_axis() {
        // the second line starts later (older history had no such reading): its points must not
        // be stretched to the left edge
        let c = make_chart(
            "x",
            String::new(),
            String::new(),
            Unit::Plain,
            10.0,
            0,
            100,
            vec![
                Series::new("a", vec![(0, 1.0), (100, 1.0)]),
                Series::new("b", vec![(50, 5.0), (100, 5.0)]),
            ],
        );
        assert_eq!(c.t0, 0);
        assert_eq!(c.lines[1].points, "120.0,30.0 240.0,30.0");
        assert!(c.lines[0].area.ends_with("240.0,60.0 0.0,60.0"));
        // a newest point short of the right edge: the area drops straight down from it
        let d = make_chart(
            "x",
            String::new(),
            String::new(),
            Unit::Plain,
            10.0,
            0,
            120,
            vec![Series::new("a", vec![(0, 1.0), (60, 1.0)])],
        );
        assert_eq!(d.lines[0].area, "0.0,54.0 120.0,54.0 120.0,60.0 0.0,60.0");
        assert!(c.lines[1].area.is_empty());
    }

    #[test]
    fn top_lists_rank_by_average_and_use_short_names() {
        let mut m = Metrics::default();
        m.samples.push_back(sample(1000, 10.0));
        for (name, cpu) in [("a", 1.0), ("b", 50.0), ("c", 5.0)] {
            m.per
                .entry(name.into())
                .or_default()
                .short
                .extend([(900, cpu, (1 << 20) as f64), (1000, cpu, (3 << 20) as f64)]);
        }
        m.containers.push(ContainerUsage {
            name: "dockwren-wp-b-1".into(),
            group: "wp".into(),
            service: "b".into(),
            ..Default::default()
        });
        m.per.insert("dockwren-wp-b-1".into(), m.per["b"].clone());
        let tops = top_lists(&m, 0, 1000, 3600);
        assert_eq!(tops.len(), 2);
        let first: Vec<&str> = tops[0].rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(&first[..2], ["b", "dockwren-wp-b-1"]);
        assert_eq!(tops[0].rows[0].value, "50.0%");
        assert_eq!(tops[1].rows[0].value, "2.0 MB");
        assert!(tops[0].rows.len() <= TOP_ROWS);
        assert!(top_lists(&Metrics::default(), 0, 1000, 3600).is_empty());
    }

    #[test]
    fn disk_forecast_shows_on_the_chart() {
        let mut m = Metrics::default();
        let day = 86400u64;
        let mut d = DiskSeries::for_test("/", 100 << 30, 50 << 30, 50.0);
        // +5 points a day for 5 days: full in ~10 days
        d.pct = (0..=5).map(|i| (i * day, 25.0 + 5.0 * i as f64)).collect();
        m.disks.push(d);
        m.long.push_back(sample(5 * day, 1.0));
        let html = render(&m, 5 * day, "7d");
        assert!(html.contains("at this pace"), "{html}");
        assert!(html.contains("<li class=\"warn\">") && html.contains("full in ~10 days"));
    }
}
