//! This PC's load, and the load of each console's programs, for the bottom bar. Measured in a
//! thread of its own every two seconds (the first numbers come after one round).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Clone, Debug, Default)]
pub struct Stats {
    /// The whole PC: CPU 0..100 %, memory used and total (bytes).
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    /// Per console ("space/pane"): CPU 0..100 % of the PC and memory, its whole process tree.
    pub per: HashMap<String, (f32, u64)>,
    /// The last two minutes (oldest first), for the PC and for each console.
    pub history: Vec<(f32, u64)>,
    pub per_history: HashMap<String, Vec<(f32, u64)>>,
}

/// Samples kept: 60 rounds of 2 s.
pub const HISTORY: usize = 60;

fn push(h: &mut Vec<(f32, u64)>, x: (f32, u64)) {
    h.push(x);
    if h.len() > HISTORY {
        h.remove(0);
    }
}

#[derive(Default, Clone)]
pub struct SysStats {
    out: Arc<Mutex<Stats>>,
    /// The process to measure for each console: its supervisor (the tree under it counts).
    roots: Arc<Mutex<HashMap<String, u32>>>,
    started: Arc<std::sync::atomic::AtomicBool>,
}

impl SysStats {
    /// The latest numbers (all zero until the first round).
    pub fn get(&self) -> Stats {
        self.out.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Which consoles to measure, and their supervisor pid; starts the thread the first time.
    pub fn watch(&self, roots: HashMap<String, u32>) {
        if let Ok(mut r) = self.roots.lock() {
            *r = roots;
        }
        if self
            .started
            .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            return;
        }
        let (out, roots) = (self.out.clone(), self.roots.clone());
        let _ = std::thread::Builder::new()
            .name("sysstats".into())
            .spawn(move || {
                let Ok(mut sys) = System::new() else { return };
                let mut history: Vec<(f32, u64)> = Vec::new();
                let mut per_history: HashMap<String, Vec<(f32, u64)>> = HashMap::new();
                loop {
                    sys.refresh_cpu_usage();
                    sys.refresh_memory();
                    sys.refresh_processes_specifics(
                        ProcessesToUpdate::All,
                        true,
                        // without threads: on Linux each reports its process's memory again
                        ProcessRefreshKind::nothing()
                            .with_cpu()
                            .with_memory()
                            .without_tasks(),
                    );
                    let cores = sys.cpus().len().max(1) as f32;
                    let mut kids: HashMap<Pid, Vec<Pid>> = HashMap::new();
                    for (pid, p) in sys.processes() {
                        if let Some(parent) = p.parent() {
                            kids.entry(parent).or_default().push(*pid);
                        }
                    }
                    let want = roots.lock().map(|r| r.clone()).unwrap_or_default();
                    let mut per = HashMap::new();
                    for (t, root) in want {
                        let (mut cpu, mut mem) = (0.0f32, 0u64);
                        let mut stack = vec![Pid::from_u32(root)];
                        let mut seen = 0;
                        while let Some(pid) = stack.pop() {
                            seen += 1;
                            if seen > 500 {
                                break;
                            }
                            if let Some(p) = sys.process(pid) {
                                cpu += p.cpu_usage();
                                mem += p.memory();
                            }
                            if let Some(k) = kids.get(&pid) {
                                stack.extend(k.iter().copied());
                            }
                        }
                        per.insert(t, (cpu / cores, mem));
                    }
                    let cpu = sys.global_cpu_usage();
                    push(&mut history, (cpu, sys.used_memory()));
                    per_history.retain(|t, _| per.contains_key(t));
                    for (t, x) in &per {
                        push(per_history.entry(t.clone()).or_default(), *x);
                    }
                    if let Ok(mut o) = out.lock() {
                        *o = Stats {
                            cpu,
                            mem_used: sys.used_memory(),
                            mem_total: sys.total_memory(),
                            per,
                            history: history.clone(),
                            per_history: per_history.clone(),
                        };
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            });
    }
}

/// A small chart of CPU (line) and memory (filled), for a tooltip. `mem_max`: memory scale.
pub fn sparkline(ui: &mut eframe::egui::Ui, h: &[(f32, u64)], mem_max: u64, title: &str) {
    use eframe::egui::{pos2, vec2, Pos2, Sense, Shape, Stroke};
    ui.label(
        eframe::egui::RichText::new(title)
            .small()
            .color(crate::theme::muted()),
    );
    let (rect, _) = ui.allocate_exact_size(vec2(220.0, 56.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 4.0, crate::theme::card());
    if h.len() >= 2 {
        // newest at the right edge; a short history starts part way in
        let off = HISTORY - h.len();
        let x = |i: usize| rect.left() + rect.width() * (off + i) as f32 / (HISTORY - 1) as f32;
        let y = |f: f32| rect.bottom() - 2.0 - (rect.height() - 4.0) * f.clamp(0.0, 1.0);
        let mem_max = mem_max.max(h.iter().map(|s| s.1).max().unwrap_or(1)).max(1) as f32;
        let mem: Vec<Pos2> = h
            .iter()
            .enumerate()
            .map(|(i, s)| pos2(x(i), y(s.1 as f32 / mem_max)))
            .collect();
        let fill = crate::theme::accent().gamma_multiply(0.35);
        for w in mem.windows(2) {
            p.add(Shape::convex_polygon(
                vec![
                    pos2(w[0].x, rect.bottom()),
                    w[0],
                    w[1],
                    pos2(w[1].x, rect.bottom()),
                ],
                fill,
                Stroke::NONE,
            ));
        }
        // CPU scaled to its peak (at least 10 %), so one busy core still shows
        let peak = h.iter().map(|s| s.0).fold(10.0f32, f32::max).min(100.0);
        let cpu: Vec<Pos2> = h
            .iter()
            .enumerate()
            .map(|(i, s)| pos2(x(i), y(s.0 / peak)))
            .collect();
        p.add(Shape::line(cpu, Stroke::new(1.5, crate::theme::running())));
    }
    let peak = h.iter().map(|s| s.0).fold(0.0f32, f32::max);
    let (cpu_now, mem_now) = h.last().copied().unwrap_or_default();
    ui.label(
        eframe::egui::RichText::new(format!("— CPU {cpu_now:.0}% now, peak {peak:.0}%"))
            .small()
            .color(crate::theme::running()),
    );
    ui.label(
        eframe::egui::RichText::new(if mem_max > 0 {
            format!("▮ Memory {} of {}", bytes(mem_now), bytes(mem_max))
        } else {
            format!("▮ Memory {}", bytes(mem_now))
        })
        .small()
        .color(crate::theme::accent()),
    );
}

/// "312 MB", "1.4 GB".
pub fn bytes(n: u64) -> String {
    let mb = n as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}
