//! How hard the machine is working: CPU and memory for each session, and
//! for the whole computer, plus battery and heat.
//!
//! WHY A "SAMPLER"
//!   CPU use isn't a number you can read at one instant; it's "how much of
//!   the processor was busy over the last little while". So we take a
//!   reading, wait, take another, and compare. The `Sampler` keeps the
//!   previous reading between calls:
//!     * the menu bar app keeps one Sampler for its whole life, so each
//!       refresh reports CPU over the last few seconds;
//!     * the command-line tool makes a new one, takes two readings a fifth
//!       of a second apart, and reports that.
//!
//! WHAT "CPU %" MEANS HERE
//!   Like Activity Monitor and `top`: 100% is one processor core fully
//!   busy. A session running a build on 4 cores can show 400%. The machine
//!   total is the average across all cores (0–100%).
//!
//! PER SESSION
//!   A session's usage is the Claude process plus everything it started:
//!   the shells, builds, tests and servers it runs. That's what tells you
//!   which session is making your fans spin.
//!
//! GPU
//!   macOS reports how busy the graphics processor is, for the whole Mac
//!   (not per app), through `ioreg` ("Device Utilization %"). Local models
//!   in LM Studio, Ollama and llama.cpp mostly run on the GPU, so this is
//!   where their work shows up. Not shown on Linux or Windows yet.
//!
//! BATTERY AND HEAT
//!   macOS: read from `pmset` (battery, and any thermal warning macOS has
//!   recorded) and from the memory-pressure level (`sysctl`). Linux: from
//!   /sys/class/power_supply. Windows: not shown yet.
//!
//! HOW OFTEN
//!   CPU and memory come from the Sampler and are fresh on every refresh.
//!   GPU, battery, heat and memory pressure (`SlowReadings`) mean running
//!   other programs, so the menu bar app and `--watch` take them every 15
//!   seconds (60 with no sessions running) and keep the last values in
//!   between; see schedule.rs. A one-off run takes them fresh.

use serde::Serialize;
use std::collections::HashMap;
use sysinfo::{
    CpuRefreshKind, MemoryRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind,
    System,
};

/// CPU and memory for one session (the process and everything it started).
#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    /// 100 = one core fully busy.
    pub cpu_percent: f32,
    /// Memory actually in use (resident), in bytes.
    pub memory_bytes: u64,
}

/// The whole machine.
#[derive(Serialize, Clone, Debug, Default)]
pub struct Machine {
    /// Average across all cores, 0–100.
    pub cpu_percent: f32,
    pub cores: usize,
    pub memory_used_bytes: u64,
    pub memory_total_bytes: u64,
    /// How busy the GPU is, 0–100, for the whole machine (macOS only).
    pub gpu_percent: Option<f32>,
    /// "normal", "warning" or "critical" (macOS); None elsewhere.
    pub memory_pressure: Option<String>,
    pub battery: Option<Battery>,
    /// "normal", or the warning macOS has recorded (macOS only).
    pub thermal: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    /// "charging", "discharging", "charged", "not charging", ...
    pub state: String,
    /// e.g. "0:46" (hours:minutes), when the system has an estimate.
    pub remaining: Option<String>,
}

/// The machine readings that mean running another program on macOS
/// (`ioreg`, `pmset`, `sysctl`) or reading files on Linux: GPU, memory
/// pressure, battery and heat. They change slowly and cost more than the
/// CPU and memory figures, so the menu bar app and `--watch` take them
/// less often than every refresh (see schedule.rs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlowReadings {
    pub gpu_percent: Option<f32>,
    pub memory_pressure: Option<String>,
    pub battery: Option<Battery>,
    pub thermal: Option<String>,
}

impl SlowReadings {
    /// Take them all now.
    pub fn read() -> Self {
        SlowReadings {
            gpu_percent: gpu(),
            memory_pressure: memory_pressure(),
            battery: battery(),
            thermal: thermal(),
        }
    }
}

/// Keeps the previous reading so CPU use can be worked out (see top).
pub struct Sampler {
    sys: Option<System>,
    samples: u32,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    pub fn new() -> Self {
        let kinds = RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing().with_usage())
            .with_memory(MemoryRefreshKind::nothing().with_ram());
        Sampler {
            sys: System::new_with_specifics(kinds).ok(),
            samples: 0,
        }
    }

    /// Take a reading. The very first time, take two a moment apart, since
    /// one reading alone can't give a CPU percentage.
    pub fn sample(&mut self) {
        self.refresh();
        if self.samples == 1 {
            std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
            self.refresh();
        }
    }

    fn refresh(&mut self) {
        let Some(sys) = self.sys.as_mut() else { return };
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory(),
        );
        self.samples += 1;
    }

    /// CPU and memory of one process on its own.
    fn process(&self, pid: u32) -> Usage {
        self.sys
            .as_ref()
            .and_then(|s| s.process(Pid::from_u32(pid)))
            .map(|p| Usage {
                cpu_percent: p.cpu_usage(),
                memory_bytes: p.memory(),
            })
            .unwrap_or_default()
    }

    /// CPU and memory of `pid` plus all its descendants. `children` maps a
    /// process id to the ids of the processes it started.
    pub fn tree(&self, pid: u32, children: &HashMap<u32, Vec<u32>>) -> Usage {
        self.tree_without(pid, children, &std::collections::HashSet::new())
    }

    /// Like `tree`, but leaves out the processes in `skip` and everything
    /// they started. Sessions use this to leave out their helper agents
    /// (see helpers.rs): each helper has its own row with its own CPU and
    /// memory, so counting it in the parent's row too would count it twice.
    pub fn tree_without(
        &self,
        pid: u32,
        children: &HashMap<u32, Vec<u32>>,
        skip: &std::collections::HashSet<u32>,
    ) -> Usage {
        let mut total = Usage::default();
        for p in tree_pids(pid, children, skip) {
            let u = self.process(p);
            total.cpu_percent += u.cpu_percent;
            total.memory_bytes += u.memory_bytes;
        }
        total
    }

    /// The whole machine right now, every reading fresh.
    pub fn machine(&self) -> Machine {
        self.machine_with(SlowReadings::read())
    }

    /// The whole machine: CPU and memory from this sampler's latest
    /// reading, the rest from `slow`, which may have been taken a little
    /// earlier (see schedule.rs).
    pub fn machine_with(&self, slow: SlowReadings) -> Machine {
        let mut m = Machine {
            gpu_percent: slow.gpu_percent,
            memory_pressure: slow.memory_pressure,
            battery: slow.battery,
            thermal: slow.thermal,
            ..Default::default()
        };
        if let Some(sys) = &self.sys {
            m.cpu_percent = sys.global_cpu_usage();
            m.cores = sys.cpus().len();
            m.memory_used_bytes = sys.used_memory();
            m.memory_total_bytes = sys.total_memory();
        }
        m
    }
}

/// `pid` and every process below it, except those in `skip` and what they
/// started. `pid` itself is always included, even if it's in `skip`.
pub(crate) fn tree_pids(
    pid: u32,
    children: &HashMap<u32, Vec<u32>>,
    skip: &std::collections::HashSet<u32>,
) -> Vec<u32> {
    let mut out = Vec::new();
    let mut stack = vec![pid];
    let mut seen = std::collections::HashSet::new();
    while let Some(p) = stack.pop() {
        // `seen` guards against loops if process ids get reused.
        if !seen.insert(p) || (p != pid && skip.contains(&p)) {
            continue;
        }
        out.push(p);
        if let Some(kids) = children.get(&p) {
            stack.extend(kids);
        }
    }
    out
}

/// 268_435_456 -> "256 MB", 19_542_101_000 -> "18.2 GB".
pub fn human_bytes(b: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = b as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else {
        format!("{:.0} MB", b / MB)
    }
}

/// One line about the machine, e.g.
/// "CPU 23% · Memory 18.2 of 36.0 GB · Battery 7%, discharging (0:46 left) · Thermal normal".
pub fn summary(m: &Machine) -> String {
    let mut parts = vec![format!("CPU {:.0}%", m.cpu_percent)];
    if let Some(g) = m.gpu_percent {
        parts.push(format!("GPU {g:.0}%"));
    }
    if m.memory_total_bytes > 0 {
        let mut mem = format!(
            "Memory {} of {}",
            human_bytes(m.memory_used_bytes).trim_end_matches(" GB"),
            human_bytes(m.memory_total_bytes)
        );
        if let Some(p) = m.memory_pressure.as_deref().filter(|p| *p != "normal") {
            mem.push_str(&format!(" ({p} pressure)"));
        }
        parts.push(mem);
    }
    if let Some(b) = &m.battery {
        parts.push(battery_text(b));
    }
    if let Some(t) = &m.thermal {
        parts.push(format!("Thermal {t}"));
    }
    parts.join(" · ")
}

/// The short readout next to the menu bar icon, every number labelled:
/// "2 busy · CPU 23% · GPU 87%", plus "🪫6%" when the battery is at or
/// below `low_battery`% and not plugged in. "busy" is left out when no
/// session is busy, and GPU when it can't be read (Linux, Windows).
pub fn status_line(busy: usize, m: &Machine, low_battery: u8) -> String {
    let mut parts = Vec::new();
    if busy > 0 {
        parts.push(format!("{busy} busy"));
    }
    parts.push(format!("CPU {:.0}%", m.cpu_percent));
    if let Some(g) = m.gpu_percent {
        parts.push(format!("GPU {g:.0}%"));
    }
    if let Some(b) = low_battery_badge(m, low_battery) {
        parts.push(b);
    }
    parts.join(" · ")
}

/// "🪫6%" when the battery is at or below `low_battery`% and not plugged
/// in; otherwise None.
pub fn low_battery_badge(m: &Machine, low_battery: u8) -> Option<String> {
    m.battery
        .as_ref()
        .filter(|b| b.percent <= low_battery && b.state == "discharging")
        .map(|b| format!("🪫{}%", b.percent))
}

/// "Battery 7%, discharging (0:46 left)" or "Battery 40%, charging (full in 1:10)".
/// While charging, macOS's estimate is the time until full, not time left.
pub fn battery_text(b: &Battery) -> String {
    match &b.remaining {
        Some(r) if b.state == "discharging" => {
            format!("Battery {}%, discharging ({r} left)", b.percent)
        }
        // "charging", or "finishing charge" near the end.
        Some(r) => format!("Battery {}%, {} (full in {r})", b.percent, b.state),
        None => format!("Battery {}%, {}", b.percent, b.state),
    }
}

// ---------------------------------------------------------------------------
// GPU
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn gpu() -> Option<f32> {
    parse_ioreg_gpu(&crate::procs::run(
        "ioreg",
        &["-r", "-d", "1", "-c", "IOAccelerator"],
    ))
}

#[cfg(not(target_os = "macos"))]
fn gpu() -> Option<f32> {
    None
}

/// Find `"Device Utilization %"=12` in `ioreg` output. Macs with more than
/// one GPU list each; take the busiest.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn parse_ioreg_gpu(out: &str) -> Option<f32> {
    const KEY: &str = "\"Device Utilization %\"=";
    out.match_indices(KEY)
        .filter_map(|(i, _)| {
            let rest = &out[i + KEY.len()..];
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            // A percentage can't be over 100. (A long run of digits would
            // otherwise read as "infinity" and show as "GPU inf%".)
            digits.parse::<f32>().ok().map(|p| p.min(100.0))
        })
        .reduce(f32::max)
}

// ---------------------------------------------------------------------------
// Battery
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn battery() -> Option<Battery> {
    parse_pmset_batt(&crate::procs::run("pmset", &["-g", "batt"]))
}

/// Read `pmset -g batt` output, e.g.
/// ` -InternalBattery-0 (id=…)<TAB>7%; discharging; 0:46 remaining present: true`.
/// Desktops (no battery) print no such line, so this returns None.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn parse_pmset_batt(out: &str) -> Option<Battery> {
    let line = out.lines().find(|l| l.contains("InternalBattery"))?;
    let after_tab = line.split('\t').nth(1)?;
    let mut fields = after_tab.split(';').map(str::trim);
    let percent = fields
        .next()?
        .trim_end_matches('%')
        .parse::<u8>()
        .ok()?
        .min(100);
    let state = fields.next().unwrap_or("").to_string();
    let remaining = fields
        .next()
        .and_then(|r| r.split_whitespace().next())
        .filter(|r| r.contains(':') && *r != "0:00")
        .map(str::to_string);
    Some(Battery {
        percent,
        state,
        remaining,
    })
}

#[cfg(target_os = "linux")]
fn battery() -> Option<Battery> {
    read_sysfs_battery(std::path::Path::new("/sys/class/power_supply"))
}

/// Read the computer's own battery from a folder laid out like Linux's
/// /sys/class/power_supply, e.g. from its BAT0 folder. Wireless mice,
/// keyboards and headsets are listed there too; the kernel marks those with
/// the scope "Device", so they're skipped.
#[cfg(any(target_os = "linux", test))]
fn read_sysfs_battery(folder: &std::path::Path) -> Option<Battery> {
    let read = |dir: &std::path::Path, f: &str| {
        std::fs::read_to_string(dir.join(f))
            .ok()
            .map(|s| s.trim().to_string())
    };
    let mut supplies: Vec<_> = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    supplies.sort(); // BAT0 before BAT1, every time
    let dir = supplies.into_iter().find(|p| {
        read(p, "type").as_deref() == Some("Battery")
            && read(p, "scope").as_deref() != Some("Device")
    })?;
    Some(Battery {
        // A percentage can't be over 100, though a worn or badly
        // calibrated battery can report more (as macOS's pmset can).
        percent: read(&dir, "capacity")?.parse::<u8>().ok()?.min(100),
        state: read(&dir, "status").unwrap_or_default().to_lowercase(),
        remaining: None,
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn battery() -> Option<Battery> {
    None
}

// ---------------------------------------------------------------------------
// Heat and memory pressure (macOS)
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn thermal() -> Option<String> {
    parse_pmset_therm(&crate::procs::run("pmset", &["-g", "therm"]))
}

#[cfg(not(target_os = "macos"))]
fn thermal() -> Option<String> {
    None
}

/// `pmset -g therm` says "No thermal warning level has been recorded" when
/// all is well; otherwise it prints the warning level macOS has set, e.g.
/// "Thermal Warning Level = 2". Anything else (pmset failed, printed
/// nothing, or printed something we don't recognise) is None: the heat is
/// unknown and left out, rather than shown as "normal" when it might not be.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn parse_pmset_therm(out: &str) -> Option<String> {
    let mut all_clear = false;
    for l in out.lines().map(str::trim) {
        let lower = l.to_ascii_lowercase();
        if !lower.contains("thermal warning level") {
            continue;
        }
        if lower.starts_with("note: no") {
            all_clear = true;
            continue;
        }
        // The level is what follows the last '=' or ':'. Only a plain
        // number counts, so odd output can't put stray text in the menu.
        let level = l.rsplit(['=', ':']).next().unwrap_or("").trim();
        if !level.is_empty() && level.len() <= 4 && level.bytes().all(|b| b.is_ascii_digit()) {
            return Some(format!("warning ({level})"));
        }
    }
    all_clear.then(|| "normal".into())
}

#[cfg(target_os = "macos")]
fn memory_pressure() -> Option<String> {
    // macOS's own level: 1 normal, 2 warning, 4 critical.
    let level = crate::procs::run("sysctl", &["-n", "kern.memorystatus_vm_pressure_level"]);
    Some(
        match level.trim() {
            "1" => "normal",
            "2" => "warning",
            "4" => "critical",
            _ => return None,
        }
        .to_string(),
    )
}

#[cfg(not(target_os = "macos"))]
fn memory_pressure() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_lines() {
        let out = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=35586147)\t7%; discharging; 0:46 remaining present: true\n\tBattery Warning: Early\n";
        assert_eq!(
            parse_pmset_batt(out),
            Some(Battery {
                percent: 7,
                state: "discharging".into(),
                remaining: Some("0:46".into())
            })
        );
        let filling = Battery {
            percent: 40,
            state: "charging".into(),
            remaining: Some("1:10".into()),
        };
        assert_eq!(
            battery_text(&filling),
            "Battery 40%, charging (full in 1:10)"
        );
        let nearly_full = Battery {
            percent: 97,
            state: "finishing charge".into(),
            remaining: Some("0:08".into()),
        };
        assert_eq!(
            battery_text(&nearly_full),
            "Battery 97%, finishing charge (full in 0:08)"
        );
        let charging = " -InternalBattery-0 (id=1)\t100%; charged; 0:00 remaining present: true";
        assert_eq!(parse_pmset_batt(charging).unwrap().remaining, None);
        let estimating = " -InternalBattery-0 (id=1)\t54%; charging; (no estimate) present: true";
        let b = parse_pmset_batt(estimating).unwrap();
        assert_eq!(
            (b.percent, b.state.as_str(), b.remaining),
            (54, "charging", None)
        );
        // A desktop Mac: no battery line at all.
        assert_eq!(parse_pmset_batt("Now drawing from 'AC Power'\n"), None);
        // Nonsense over 100% is capped.
        let odd = " -InternalBattery-0 (id=4)\t180%; charging; 1:10 remaining\n";
        assert_eq!(parse_pmset_batt(odd).unwrap().percent, 100);
    }

    #[test]
    fn gpu_lines() {
        let out = r#"| |   "PerformanceStatistics" = {"In use system memory"=784105472,"Device Utilization %"=12,"Renderer Utilization %"=12}"#;
        assert_eq!(parse_ioreg_gpu(out), Some(12.0));
        let two = r#""Device Utilization %"=3 ... "Device Utilization %"=87"#;
        assert_eq!(parse_ioreg_gpu(two), Some(87.0));
        assert_eq!(parse_ioreg_gpu("nothing here"), None);
        // Nonsense numbers are capped at 100%, never "inf".
        let huge = format!("\"Device Utilization %\"={}", "9".repeat(60));
        assert_eq!(parse_ioreg_gpu(&huge), Some(100.0));
        assert_eq!(parse_ioreg_gpu("\"Device Utilization %\"=250"), Some(100.0));
    }

    #[test]
    fn linux_battery_skips_wireless_devices() {
        let folder = std::env::temp_dir().join(format!("flockbar-battery-{}", std::process::id()));
        let add = |name: &str, files: &[(&str, &str)]| {
            let dir = folder.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            for (file, text) in files {
                std::fs::write(dir.join(file), format!("{text}\n")).unwrap();
            }
        };
        add("AC", &[("type", "Mains")]);
        // Sorts before BAT0, so it would be picked if it weren't skipped.
        add(
            "A-mouse",
            &[("type", "Battery"), ("scope", "Device"), ("capacity", "50")],
        );
        let only_a_mouse = read_sysfs_battery(&folder);
        add(
            "BAT0",
            &[
                ("type", "Battery"),
                ("capacity", "81"),
                ("status", "Charging"),
            ],
        );
        let laptop = read_sysfs_battery(&folder);
        // Some batteries report a little over 100 when full.
        std::fs::write(folder.join("BAT0").join("capacity"), "104\n").unwrap();
        let over_full = read_sysfs_battery(&folder).map(|b| b.percent);
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!(over_full, Some(100));
        assert_eq!(only_a_mouse, None);
        assert_eq!(
            laptop,
            Some(Battery {
                percent: 81,
                state: "charging".into(),
                remaining: None
            })
        );
    }

    #[test]
    fn thermal_lines() {
        let ok = "Note: No thermal warning level has been recorded\nNote: No performance warning level has been recorded\n";
        assert_eq!(parse_pmset_therm(ok).as_deref(), Some("normal"));
        let hot = "Thermal Warning Level = 2\n";
        assert_eq!(parse_pmset_therm(hot).as_deref(), Some("warning (2)"));
        // pmset failed (procs::run gives "" then) or printed something
        // else: unknown, not "normal".
        for unknown in [
            "",
            "\n",
            "pmset: command not found",
            "garbage\x1b[31m",
            "Thermal Warning Level = hot\x07",
        ] {
            assert_eq!(parse_pmset_therm(unknown), None, "{unknown:?}");
        }
        // ... and an unknown heat is left out of the summary.
        let m = Machine {
            thermal: parse_pmset_therm(""),
            ..Machine::default()
        };
        assert!(!summary(&m).contains("Thermal"), "{}", summary(&m));
    }

    #[test]
    fn sizes_and_summary() {
        assert_eq!(human_bytes(268_435_456), "256 MB");
        assert_eq!(human_bytes(19_542_101_000), "18.2 GB");
        let m = Machine {
            cpu_percent: 23.4,
            cores: 11,
            memory_used_bytes: 19_542_101_000,
            memory_total_bytes: 38_654_705_664,
            gpu_percent: Some(12.0),
            memory_pressure: Some("normal".into()),
            battery: Some(Battery {
                percent: 7,
                state: "discharging".into(),
                remaining: Some("0:46".into()),
            }),
            thermal: Some("normal".into()),
        };
        assert_eq!(
            summary(&m),
            "CPU 23% · GPU 12% · Memory 18.2 of 36.0 GB · Battery 7%, discharging (0:46 left) · Thermal normal"
        );
    }

    #[test]
    fn menu_bar_readout_labels_every_number() {
        let mut m = Machine {
            cpu_percent: 23.4,
            gpu_percent: Some(87.0),
            ..Default::default()
        };
        assert_eq!(status_line(2, &m, 20), "2 busy · CPU 23% · GPU 87%");
        assert_eq!(status_line(0, &m, 20), "CPU 23% · GPU 87%");
        m.gpu_percent = None;
        assert_eq!(status_line(0, &m, 20), "CPU 23%");
        m.battery = Some(Battery {
            percent: 6,
            state: "discharging".into(),
            remaining: None,
        });
        assert_eq!(status_line(1, &m, 20), "1 busy · CPU 23% · 🪫6%");
        m.battery = Some(Battery {
            percent: 6,
            state: "charging".into(),
            remaining: None,
        });
        assert_eq!(status_line(1, &m, 20), "1 busy · CPU 23%");
    }

    #[test]
    fn tree_adds_up_children() {
        // A sampler with no readings reports zero, but must still walk the
        // tree without looping.
        let s = Sampler {
            sys: None,
            samples: 0,
        };
        let mut kids = HashMap::new();
        kids.insert(1, vec![2, 3]);
        kids.insert(3, vec![1]); // a loop, as if an id had been reused
        assert_eq!(s.tree(1, &kids), Usage::default());
    }

    #[test]
    fn tree_leaves_out_helpers_and_what_they_started() {
        // 1 -> 2 (a shell) -> 3 (a helper agent) -> 4 (the helper's tool)
        let mut kids = HashMap::new();
        kids.insert(1, vec![2]);
        kids.insert(2, vec![3]);
        kids.insert(3, vec![4]);
        let none = std::collections::HashSet::new();
        let helpers: std::collections::HashSet<u32> = [3].into();
        let mut all = tree_pids(1, &kids, &none);
        all.sort();
        assert_eq!(all, [1, 2, 3, 4]);
        assert_eq!(tree_pids(1, &kids, &helpers), [1, 2]);
        // The helper's own row still counts itself and what it started.
        let mut own = tree_pids(3, &kids, &helpers);
        own.sort();
        assert_eq!(own, [3, 4]);
    }

    #[test]
    fn real_sample_is_sane() {
        let mut s = Sampler::new();
        s.sample();
        let m = s.machine();
        assert!(m.cores >= 1);
        assert!(m.memory_total_bytes > 0);
        assert!((0.0..=100.0).contains(&m.cpu_percent));
        // This test process itself uses some memory.
        let me = s.tree(std::process::id(), &HashMap::new());
        assert!(me.memory_bytes > 0);
    }
}

/// Property tests: proptest makes up hundreds of inputs (random text, and
/// random but well-formed `pmset` / `ioreg` output) and checks rules that
/// must hold for all of them. Above all, odd output from a system tool
/// must never crash flockbar.
#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    fn any_battery() -> impl Strategy<Value = Option<Battery>> {
        proptest::option::of(
            (
                any::<u8>(),
                any::<String>(),
                proptest::option::of(any::<String>()),
            )
                .prop_map(|(percent, state, remaining)| Battery {
                    percent,
                    state,
                    remaining,
                }),
        )
    }

    fn any_machine() -> impl Strategy<Value = Machine> {
        (
            any::<f32>(),
            any::<u64>(),
            any::<u64>(),
            proptest::option::of(any::<f32>()),
            proptest::option::of(any::<String>()),
            any_battery(),
            proptest::option::of(any::<String>()),
        )
            .prop_map(
                |(cpu, used, total, gpu, pressure, battery, thermal)| Machine {
                    cpu_percent: cpu,
                    cores: 8,
                    memory_used_bytes: used,
                    memory_total_bytes: total,
                    gpu_percent: gpu,
                    memory_pressure: pressure,
                    battery,
                    thermal,
                },
            )
    }

    proptest! {
        #[test]
        fn pmset_batt_never_panics(out in any::<String>()) {
            if let Some(b) = parse_pmset_batt(&out) {
                prop_assert!(b.percent <= 100, "{}", b.percent);
            }
        }

        /// A well-formed battery line comes back as the same reading.
        #[test]
        fn pmset_batt_round_trips(
            percent in 0u8..=100,
            state in prop_oneof![
                Just("charging"), Just("discharging"), Just("charged"),
                Just("finishing charge"), Just("AC attached")
            ],
            remaining in proptest::option::of((0u32..24, 0u32..60)),
        ) {
            let rem = match remaining {
                Some((h, m)) => format!("{h}:{m:02} remaining"),
                None => "(no estimate)".into(),
            };
            let out = format!(
                "Now drawing from 'AC Power'\n -InternalBattery-0 (id=4)\t{percent}%; {state}; {rem} present: true\n"
            );
            let b = parse_pmset_batt(&out).expect("a battery line parses");
            prop_assert_eq!(b.percent, percent);
            prop_assert_eq!(b.state.as_str(), state);
            // "0:00" means "no estimate", so it's dropped.
            let want = remaining
                .filter(|r| *r != (0, 0))
                .map(|(h, m)| format!("{h}:{m:02}"));
            prop_assert_eq!(b.remaining, want);
        }

        /// Unknown, "normal" or "warning (<number>)", never anything else.
        #[test]
        fn pmset_therm_is_normal_or_a_warning(out in any::<String>()) {
            if let Some(t) = parse_pmset_therm(&out) {
                let level = t.strip_prefix("warning (").and_then(|r| r.strip_suffix(')'));
                prop_assert!(t == "normal" || level.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())), "{}", t);
            }
        }

        #[test]
        fn ioreg_gpu_never_panics(out in any::<String>()) {
            if let Some(g) = parse_ioreg_gpu(&out) {
                prop_assert!((0.0..=100.0).contains(&g), "{}", g);
            }
        }

        /// With several GPUs listed among other text, the busiest one wins.
        #[test]
        fn ioreg_gpu_takes_the_busiest(
            values in prop::collection::vec(0u16..=100, 0..4),
            filler in "[A-Za-z0-9 ,{}=|]{0,40}",
        ) {
            let out: String = values
                .iter()
                .map(|v| format!("{filler}\"Device Utilization %\"={v},{filler}"))
                .collect();
            let want = values.iter().max().map(|v| *v as f32);
            prop_assert_eq!(parse_ioreg_gpu(&out), want);
        }

        #[test]
        fn human_bytes_always_has_a_unit(b: u64) {
            let s = human_bytes(b);
            prop_assert!(s.ends_with(" MB") || s.ends_with(" GB"), "{}", s);
        }

        /// The machine line and the menu bar readout never panic, whatever
        /// the readings (even NaN or infinite CPU figures).
        #[test]
        fn summaries_never_panic(m in any_machine(), busy: usize, low: u8) {
            let line = summary(&m);
            prop_assert!(line.starts_with("CPU "));
            let status = status_line(busy, &m, low);
            // The low-battery warning shows exactly when the battery is
            // low and not plugged in.
            let warn = m.battery.as_ref().is_some_and(|b| b.percent <= low && b.state == "discharging");
            prop_assert_eq!(status.contains('🪫'), warn);
            if let Some(b) = &m.battery {
                let want = format!("Battery {}%", b.percent);
                prop_assert!(battery_text(b).starts_with(&want));
            }
        }
    }

    proptest! {
        // Each case writes files, so fewer cases.
        #![proptest_config(ProptestConfig::with_cases(32))]

        /// Whatever the files in a Linux-style power_supply folder hold,
        /// reading it never panics, and a battery is only reported when
        /// its capacity is a real number.
        #[test]
        fn sysfs_battery_never_panics(kind in ".{0,12}", scope in ".{0,12}", capacity in ".{0,6}", status in ".{0,12}") {
            let folder = std::env::temp_dir().join(format!(
                "flockbar-battery-prop-{}",
                std::process::id()
            ));
            let dir = folder.join("BAT0");
            std::fs::create_dir_all(&dir).unwrap();
            for (f, text) in [("type", &kind), ("scope", &scope), ("capacity", &capacity), ("status", &status)] {
                std::fs::write(dir.join(f), text).unwrap();
            }
            let got = read_sysfs_battery(&folder);
            let _ = std::fs::remove_dir_all(&folder);
            if let Some(b) = got {
                prop_assert_eq!(kind.trim(), "Battery");
                prop_assert_eq!(Ok(b.percent), capacity.trim().parse::<u8>().map(|p| p.min(100)));
                prop_assert!(b.percent <= 100);
            }
        }
    }
}
