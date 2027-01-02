//! Updates in the window: check / download / install in a background thread, so the UI
//! never waits on the network. The status bar shows the state; "Restart" relaunches.

use agentdeck_core::update::{self, Available};
use eframe::egui;
use std::sync::{Arc, Mutex};

#[derive(Clone, PartialEq)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available(Box<Available>),
    /// Downloaded bytes / total.
    Installing(u64, u64),
    /// Installed; takes effect after a restart.
    Ready(String),
    Failed(String),
}

#[derive(Clone)]
pub struct Updater {
    state: Arc<Mutex<State>>,
}

impl Updater {
    pub fn new() -> Updater {
        Updater {
            state: Arc::new(Mutex::new(State::Idle)),
        }
    }

    pub fn state(&self) -> State {
        self.state.lock().map(|s| s.clone()).unwrap_or(State::Idle)
    }

    fn set(&self, s: State, ctx: &egui::Context) {
        if let Ok(mut x) = self.state.lock() {
            *x = s;
        }
        ctx.request_repaint();
    }

    pub fn busy(&self) -> bool {
        matches!(self.state(), State::Checking | State::Installing(..))
    }

    /// Notice an update made outside this window (`agentdeck update`, the installer) and offer
    /// the restart for it. Looks at the program files every few seconds.
    pub fn watch(&self, ctx: &egui::Context) {
        let Ok(dir) = update::install_dir() else {
            return;
        };
        let me = self.clone();
        let ctx = ctx.clone();
        let mut seen = update::programs_stamp(&dir);
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let now = update::programs_stamp(&dir);
            // while this window installs, it reports the result itself
            if now == seen || me.busy() {
                continue;
            }
            seen = now;
            if let Some(v) = update::newer_installed(&dir) {
                me.set(State::Ready(v), &ctx);
            }
        });
    }

    /// Look for a new version; with `then_install`, install it right away.
    pub fn check(&self, ctx: &egui::Context, then_install: bool) {
        // an installed version waiting for its restart stays offered
        if self.busy() || matches!(self.state(), State::Ready(_)) {
            return;
        }
        self.set(State::Checking, ctx);
        let me = self.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || match update::check() {
            Ok(None) => me.set(State::UpToDate, &ctx),
            Ok(Some(av)) => {
                if then_install {
                    me.run_install(av, &ctx);
                } else {
                    me.set(State::Available(Box::new(av)), &ctx);
                }
            }
            Err(e) => me.set(State::Failed(format!("{e:#}")), &ctx),
        });
    }

    pub fn install(&self, ctx: &egui::Context) {
        if let State::Available(av) = self.state() {
            let me = self.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || me.run_install(*av, &ctx));
        }
    }

    fn run_install(&self, av: Available, ctx: &egui::Context) {
        self.set(State::Installing(0, av.size), ctx);
        let dir = match update::work_dir() {
            Ok(d) => d,
            Err(e) => return self.set(State::Failed(format!("{e:#}")), ctx),
        };
        let me = self.clone();
        let c2 = ctx.clone();
        let progress = move |done: u64, total: u64| me.set(State::Installing(done, total), &c2);
        let result = update::download(&av, &dir, &progress)
            .and_then(|zip| update::extract(&zip, &dir))
            .and_then(|files| update::install(&files, &update::install_dir()?, update::CURRENT));
        let _ = std::fs::remove_dir_all(&dir);
        match result {
            Ok(()) => {
                if let Ok(d) = update::install_dir() {
                    update::refresh_registration(&d, &av.version);
                }
                self.set(State::Ready(av.version), ctx)
            }
            Err(e) => self.set(State::Failed(format!("{e:#}")), ctx),
        }
    }
}

/// Start the freshly installed window and close this one.
pub fn restart(ctx: &egui::Context) {
    restart_with(ctx, &[]);
}

/// Restart, giving the new window these arguments too.
pub fn restart_with(ctx: &egui::Context, args: &[&str]) {
    if let Ok(exe) = agentdeck_core::util::current_exe() {
        // this still names the original path, which now holds the new version
        // --after-update: the new window waits for this one to finish closing
        if std::process::Command::new(&exe)
            .arg("--after-update")
            .args(args)
            .spawn()
            .is_ok()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}
