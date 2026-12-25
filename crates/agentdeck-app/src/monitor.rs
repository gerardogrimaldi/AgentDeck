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
#[derive(Default)]
pub struct Monitor {
    pub data: Snapshot,
    active: HashMap<String, Pending>,
    started: HashMap<String, Instant>,
    checked: Option<Instant>,
}
impl Monitor {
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
            if !refresh
                && self
                    .started
                    .get(&id)
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(telemetry::INTERVAL))
            {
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
