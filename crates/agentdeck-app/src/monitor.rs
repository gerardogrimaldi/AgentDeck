use agentdeck_core::{
    model::Config,
    telemetry::{self, Sample, Snapshot},
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::{
    collections::HashMap,
    path::Path,
    sync::mpsc::{Receiver, TryRecvError},
    time::{Duration, Instant},
};
struct Pending {
    rx: Receiver<Option<Sample>>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
/// How long to wait between rounds after `fails` failed ones in a row: the normal interval,
/// doubled per failure, at most a minute.
pub fn backoff(fails: u32) -> Duration {
    Duration::from_secs((telemetry::INTERVAL << fails.min(4)).min(60))
}
#[derive(Default)]
pub struct Monitor {
    pub data: Snapshot,
    active: HashMap<String, Pending>,
    started: HashMap<String, Instant>,
    /// Failed rounds in a row per target: an unreachable machine is asked less often.
    fails: HashMap<String, u32>,
    checked: Option<Instant>,
    /// Whether anything outside a layout wants samples, and when that was last looked at.
    wanted: Option<(Instant, bool)>,
}
impl Monitor {
    /// A remote machine turned on for sampling, or a refresh asked through MCP. (The
    /// `telemetry` folder itself stays once made, so its presence means nothing.)
    pub fn wanted(&mut self, home: &Path) -> bool {
        if let Some((at, v)) = self.wanted {
            if at.elapsed() < Duration::from_secs(2) {
                return v;
            }
        }
        let dir = home.join("telemetry");
        let v = dir.join("refresh").is_file()
            || std::fs::read_dir(&dir).is_ok_and(|d| {
                d.flatten()
                    .any(|e| e.file_name().to_string_lossy().ends_with(".enabled"))
            });
        self.wanted = Some((Instant::now(), v));
        v
    }
    pub fn tick(&mut self, home: &Path, cfg: &Config) {
        if self
            .checked
            .is_some_and(|v| v.elapsed() < Duration::from_millis(500))
        {
            return;
        }
        self.checked = Some(Instant::now());
        let targets = telemetry::targets(cfg);
        let refresh = std::fs::remove_file(home.join("telemetry/refresh")).is_ok();
        let mut dirty = false;
        let mut wanted = vec![("@local".to_owned(), None)];
        wanted.extend(
            targets
                .into_iter()
                .filter(|(id, _)| telemetry::enabled(home, id))
                .map(|(id, r)| (id, Some(r))),
        );
        let keep = |id: &String| wanted.iter().any(|(k, _)| id == k);
        self.started.retain(|id, _| keep(id));
        self.fails.retain(|id, _| keep(id));
        self.data.retain(|id, _| {
            dirty |= !keep(id);
            keep(id)
        });
        self.active.retain(|id, rx| {
            if !keep(id) {
                rx.cancel.store(true, Ordering::Relaxed);
                return matches!(rx.rx.try_recv(), Err(TryRecvError::Empty));
            }
            let sample = match rx.rx.try_recv() {
                Ok(v) => v,
                Err(TryRecvError::Empty) => return true,
                Err(_) => None,
            };
            if rx.cancel.load(Ordering::Relaxed) {
                return false;
            }
            if sample.is_some() {
                self.fails.remove(id);
            } else {
                *self.fails.entry(id.clone()).or_default() += 1;
            }
            let entry = self.data.entry(id.clone()).or_default();
            entry.failed = sample.is_none();
            if sample.is_some() {
                entry.sample = sample;
            }
            dirty = true;
            false
        });
        if dirty {
            let _ = telemetry::publish(home, &self.data);
        }
        // Give unsampled and oldest targets priority when workers are saturated.
        wanted.sort_by_key(|(id, _)| self.started.get(id).copied());
        for (id, r) in wanted {
            if self.active.contains_key(&id) || self.active.len() >= 8 {
                continue;
            }
            let wait = backoff(self.fails.get(&id).copied().unwrap_or(0));
            if !refresh && self.started.get(&id).is_some_and(|t| t.elapsed() < wait) {
                continue;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            self.started.insert(id.clone(), Instant::now());
            let cancel = Arc::new(AtomicBool::new(false));
            self.active.insert(
                id,
                Pending {
                    rx,
                    cancel: cancel.clone(),
                },
            );
            let _ = std::thread::Builder::new()
                .name("machine-sample".into())
                .spawn(move || {
                    let sample = match r {
                        None => telemetry::local(),
                        Some(r) => telemetry::collect(&r, &cancel),
                    };
                    let _ = tx.send(sample.ok());
                });
        }
    }
    pub fn label(&self, id: &str) -> String {
        let Some(entry) = self.data.get(id) else {
            return "Waiting for sample".into();
        };
        let Some(s) = &entry.sample else {
            return "Unavailable".into();
        };
        let pct = |n: Option<f32>| n.map_or_else(|| "n/a".into(), |n| format!("{n:.0}%"));
        let usage = |used: Option<u64>, total: Option<u64>| {
            pct(used.zip(total).map(|(a, b)| 100. * a as f32 / b as f32))
        };
        format!(
            "{}CPU {}   RAM {}   Disk {}",
            if entry.failed || s.stale(telemetry::now()) {
                format!("Stale ({}s ago)   ", telemetry::now().saturating_sub(s.at))
            } else {
                String::new()
            },
            pct(s.cpu),
            usage(s.memory_used, s.memory_total),
            usage(
                s.disk_total.zip(s.disk_available).map(|(t, a)| t - a),
                s.disk_total
            )
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_unreachable_machine_is_asked_less_often() {
        let secs: Vec<_> = (0..7).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(secs, [5, 10, 20, 40, 60, 60, 60]);
    }
    #[test]
    fn an_old_telemetry_folder_alone_does_not_keep_sampling() {
        let home = std::env::temp_dir().join(format!("agentdeck-monitor-{}", std::process::id()));
        let dir = home.join("telemetry");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("samples.json"), "{}").unwrap();
        assert!(!Monitor::default().wanted(&home));
        std::fs::write(dir.join("0123456789abcdef01234567.enabled"), "1").unwrap();
        assert!(Monitor::default().wanted(&home));
        std::fs::remove_dir_all(&home).unwrap();
    }
}
