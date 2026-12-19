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
                loop {
                    sys.refresh_cpu_usage();
                    sys.refresh_memory();
                    sys.refresh_processes_specifics(
                        ProcessesToUpdate::All,
                        true,
                        ProcessRefreshKind::nothing().with_cpu().with_memory(),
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
                    if let Ok(mut o) = out.lock() {
                        *o = Stats {
                            cpu: sys.global_cpu_usage(),
                            mem_used: sys.used_memory(),
                            mem_total: sys.total_memory(),
                            per,
                        };
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
            });
    }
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
