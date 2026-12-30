//! What needs you: consoles that ask, agents at work or done, Claude's colors and sessions,
//! the phone page's internet address.

use super::*;

/// Write what a console that stopped with an error showed, to look for the reason later.
fn keep_report(
    home: &Option<store::Home>,
    target: &str,
    code: i32,
    sess: &terminal::Session,
) -> Option<PathBuf> {
    let home = home.as_ref()?;
    agentdeck_core::report::write(&home.dir, target, code, &sess.recent_lines(300))
}

impl App {
    /// Notice consoles that want the user: an agent that finished working, a bell, a crash
    /// or an end, a server that became ready. Badge the tab and space; when the window is
    /// in the background also flash the taskbar and show a Windows notification.
    pub(crate) fn watch_attention(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| {
            let v = i.viewport();
            v.focused.unwrap_or(true) && !v.minimized.unwrap_or(false)
        });
        let visible = self.visible_consoles();
        let now = Instant::now();
        let scan_crashes = self.last_crash_scan.elapsed() > Duration::from_secs(1);
        if scan_crashes {
            self.last_crash_scan = now;
        }
        let mut raised: Vec<(String, String, bool)> = Vec::new(); // (target, what, notify)
        for (t, sess) in &self.sessions {
            let Some((space, pane)) = t
                .split_once('/')
                .and_then(|(s, p)| self.cfg.space(s).and_then(|sp| sp.pane(p).map(|p| (sp, p))))
            else {
                continue;
            };
            let _ = space;
            let is_agent = pane.agent.is_some() || pane.kind == PaneKind::Agent;
            let wants = |n: &str| pane.startup.notify.iter().any(|x| x == n);
            let act = &sess.activity;
            let bell = act.bell.swap(false, std::sync::atomic::Ordering::Relaxed);
            // picked up again a moment ago: what its screen says now was there before (its output
            // is being replayed): an end, an agent's bell after a reply, its notifications and
            // status are old, not news, for consoles and agents alike
            if self.quiet_until.get(t).is_some_and(|u| now < *u) {
                if sess.exited() || crash_code(sess).is_some() {
                    self.exit_seen.insert(t.clone());
                    self.crash_seen.insert(t.clone());
                }
                let act = &sess.activity;
                act.bell.store(false, std::sync::atomic::Ordering::Relaxed);
                act.status_new
                    .store(false, std::sync::atomic::Ordering::Relaxed);
                if let Ok(mut n) = act.notes.lock() {
                    n.clear();
                }
                continue;
            }
            if sess.exited() {
                if self.exit_seen.insert(t.clone()) {
                    // not already reported while it waited on "Press Enter"
                    let new = !self.crash_seen.contains(t);
                    // it ended on "Press Enter to close this tab" (even if Enter came before
                    // the next look at its screen): the tab closes, as it said
                    if crash_code(sess).is_some() {
                        self.crash_seen.insert(t.clone());
                    }
                    match act.exit_code() {
                        Some(c) if c != 0 => {
                            if new && !self.stopped_by_you.contains(t) {
                                if let Some(f) = keep_report(&self.home, t, c, sess) {
                                    self.reports.insert(t.clone(), f);
                                }
                            }
                            raised.push((
                                t.clone(),
                                format!("stopped with an error ({c})"),
                                wants("crash") || is_agent,
                            ))
                        }
                        _ => raised.push((t.clone(), "finished".into(), wants("exit") || is_agent)),
                    }
                }
                continue;
            }
            // a supervised pane that failed keeps its console open with this line
            if scan_crashes
                && !self.crash_seen.contains(t)
                && act.idle_for() > Duration::from_millis(300)
            {
                if let Some(code) = crash_code(sess) {
                    self.crash_seen.insert(t.clone());
                    if !self.stopped_by_you.contains(t) {
                        let n = code.trim().parse().unwrap_or(1);
                        if let Some(f) = keep_report(&self.home, t, n, sess) {
                            self.reports.insert(t.clone(), f);
                        }
                    }
                    raised.push((
                        t.clone(),
                        format!("stopped with an error ({})", code.trim()),
                        wants("crash") || is_agent,
                    ));
                }
            }
            // how long the agent has been at it, for its bell (Claude Code rings it after
            // every reply)
            if is_agent && act.idle_for() < Duration::from_millis(1500) {
                self.bell_busy.entry(t.clone()).or_insert(now);
            }
            if bell {
                if is_agent {
                    // a reply is done: worth a Windows notification only after a long one,
                    // a short one gets the badge and the taskbar flash
                    let worked = self
                        .bell_busy
                        .remove(t)
                        .map(|since| now.saturating_duration_since(since));
                    let long = worked.is_some_and(|w| w >= AGENT_TOAST_AFTER);
                    raised.push((t.clone(), "is done".into(), long));
                } else {
                    raised.push((t.clone(), "needs you".into(), true));
                }
            }
            // the program says it itself (OSC 7501): blocked = needs you
            if act
                .status_new
                .swap(false, std::sync::atomic::Ordering::Relaxed)
                && act.status.lock().ok().and_then(|s| *s) == Some(osc_notify::State::Blocked)
            {
                raised.push((t.clone(), "needs you".into(), true));
            }
            // the program's own message (OSC 9 / 777), e.g. Claude Code's notifications
            let notes: Vec<_> = act
                .notes
                .lock()
                .map(|mut n| n.drain(..).collect())
                .unwrap_or_default();
            for (title, body) in notes {
                let msg = match (title.is_empty(), body.is_empty()) {
                    (true, _) => body,
                    (false, true) => title,
                    (false, false) => format!("{title}: {body}"),
                };
                raised.push((t.clone(), format!("· {msg}"), true));
            }
            // guessing from the output: only for agents that don't say it themselves (bell /
            // OSC 9), and only once per thing you asked (input since the last time)
            let asked_since = self
                .agent_notified
                .get(t)
                .is_none_or(|at| act.input_after(*at));
            let signals = act.signals.load(std::sync::atomic::Ordering::Relaxed);
            if is_agent && !signals && asked_since {
                // working = printing (spinners, output); quiet for a few seconds after a
                // real stretch of work = done, waiting for the next prompt
                let idle = act.idle_for();
                if idle < Duration::from_millis(1500) {
                    self.agent_busy.entry(t.clone()).or_insert(now);
                } else if idle > Duration::from_secs(4) {
                    if let Some(since) = self.agent_busy.remove(t) {
                        let worked = now.saturating_duration_since(since).saturating_sub(idle);
                        if worked >= Duration::from_secs(3) && !bell {
                            raised.push((
                                t.clone(),
                                "is waiting for you".into(),
                                worked >= AGENT_TOAST_AFTER,
                            ));
                            self.agent_notified.insert(t.clone(), act.now());
                        }
                    }
                }
            }
            if self.ready_marked.contains(t) && self.ready_seen.insert(t.clone()) && wants("ready")
            {
                raised.push((t.clone(), "is ready".into(), true));
            }
        }
        self.agent_busy.retain(|t, _| self.sessions.contains_key(t));
        self.agent_notified
            .retain(|t, _| self.sessions.contains_key(t));
        self.attention.retain(|t, _| self.sessions.contains_key(t));
        if focused {
            for t in &visible {
                self.attention.remove(t);
            }
        }
        self.bell_busy.retain(|t, _| self.sessions.contains_key(t));
        for (t, what, toast) in raised {
            if focused && visible.contains(&t) {
                continue; // they are looking at it
            }
            // being closed or stopped by the user: its end is no news
            if self.close_when_done.contains(&t) || self.pending_kills.iter().any(|(k, _)| *k == t)
            {
                continue;
            }
            // for the inbox's "Recent": the last 30 things consoles wanted
            let name = self
                .cfg
                .pane_at(&t)
                .map(|p| p.display_name().to_string())
                .unwrap_or_else(|| tab_fallback(&t));
            self.history.push_front((
                t.clone(),
                name,
                what.trim_start_matches("· ").to_string(),
                now,
            ));
            self.history.truncate(30);
            // already waiting for a look: no new notification until it gets one
            let again = self.attention.contains_key(&t);
            self.attention.insert(t.clone(), what.clone());
            if !again && !focused && !notify::paused() {
                notify::flash(self.hwnd);
                if toast {
                    let (sp, name) = t
                        .split_once('/')
                        .and_then(|(s, p)| self.cfg.space(s).map(|sp| (sp, sp.pane(p))))
                        .map(|(sp, p)| {
                            (
                                sp.display_name().to_string(),
                                p.map(|p| p.display_name().to_string())
                                    .unwrap_or_else(|| tab_fallback(&t)),
                            )
                        })
                        .unwrap_or_else(|| (String::new(), t.clone()));
                    let title = format!("{name} {what}");
                    let shown = self.tray.toast(ctx, self.hwnd, &t, &title, &sp);
                    // and to the phones that turned notifications on (in the background: it
                    // goes over the network)
                    if let Some(h) = &self.home {
                        let (home, title, sp, t) =
                            (h.dir.clone(), title.clone(), sp.clone(), t.clone());
                        std::thread::spawn(move || {
                            let msg = agentdeck_core::push::Message {
                                title: &title,
                                body: &sp,
                                target: &t,
                            };
                            agentdeck_core::push::send(&home, &msg, None);
                        });
                    }
                    if let Some(h) = &self.home {
                        agentdeck_core::log::write(
                            &h.dir,
                            "window",
                            &if shown {
                                format!("notification: {title}")
                            } else {
                                format!("could not show a notification: {title}")
                            },
                        );
                    }
                }
            }
        }
        if !self.agent_busy.is_empty() {
            // keep checking while agents work, even when nothing repaints
            ctx.request_repaint_after(Duration::from_millis(700));
        } else if self.sessions.values().any(|s| !s.exited()) {
            // a quiet console can still have failed (or an agent gone idle): look again soon
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    pub(crate) fn sync_claude_colors(&mut self) {
        let mut repaint: Vec<(String, String, &'static str)> = Vec::new();
        let targets: Vec<String> = self.sessions.keys().cloned().collect();
        for t in &targets {
            let Some((sid, pid)) = t.split_once('/') else {
                continue;
            };
            // a console of the host: wait until its real start time is known (a reopened
            // window attaches later; its session file is older than the tab)
            if self.sessions.get(t).is_some_and(|s| s.is_hosted())
                && !self.console_started.contains_key(t)
            {
                continue;
            }
            let Some(space) = self.cfg.space(sid) else {
                continue;
            };
            let Some(pane) = space.pane(pid) else {
                continue;
            };
            let codex = pane
                .agent
                .as_ref()
                .filter(|a| a.kind == AgentKind::Codex && pane.remote.is_none());
            if let (Some(agent), Some(sess)) = (codex, self.sessions.get(t)) {
                if sess.exited() {
                    self.codex_watch.remove(t);
                } else if !self.codex_watch.contains_key(t) {
                    let cwd = match &sess.cwd {
                        Some(c) if !c.as_os_str().is_empty() => Some(c.clone()),
                        _ => launch::resolve(&self.cfg, sid, pid).ok().map(|s| s.cwd),
                    };
                    if let Some(cwd) = cwd {
                        let since = self.console_started.get(t).copied().unwrap_or_else(|| {
                            SystemTime::now()
                                .checked_sub(sess.activity.age())
                                .unwrap_or_else(SystemTime::now)
                        });
                        // the Codex login of the pane's account keeps its sessions in its own folder
                        let home = launch::resolve(&self.cfg, sid, pid)
                            .ok()
                            .and_then(|s| s.env.get("CODEX_HOME").cloned())
                            .map(PathBuf::from);
                        self.codex_watch.insert(
                            t.clone(),
                            codex_usage::Watch::start(cwd, agent.resume.clone(), since, home),
                        );
                    }
                }
                continue;
            }
            let claude = pane
                .agent
                .as_ref()
                .filter(|a| matches!(a.kind, AgentKind::Claude | AgentKind::OllamaClaude));
            let Some(agent) = claude.filter(|_| pane.remote.is_none()) else {
                continue;
            };
            let Some(sess) = self.sessions.get(t) else {
                continue;
            };
            if sess.exited() {
                self.claude_watch.remove(t);
                self.color_sync.remove(t);
                continue;
            }
            let effective = pane.color.clone().or_else(|| space.color.clone());
            // a pane that resumes a session: whether that session already has the color can only
            // be known once its file is found
            let resuming = agent.resume.is_some() || self.resumed.contains_key(t);
            if !self.claude_watch.contains_key(t) {
                let cwd = match &sess.cwd {
                    Some(c) if !c.as_os_str().is_empty() => c.clone(),
                    _ => match launch::resolve(&self.cfg, sid, pid) {
                        Ok(s) => s.cwd,
                        Err(_) => continue,
                    },
                };
                let since = self.console_started.get(t).copied().unwrap_or_else(|| {
                    SystemTime::now()
                        .checked_sub(sess.activity.age())
                        .unwrap_or_else(SystemTime::now)
                });
                self.claude_watch.insert(
                    t.clone(),
                    claude_color::Watch::start(
                        cwd,
                        agent
                            .resume
                            .clone()
                            .or_else(|| self.resumed.get(t).cloned())
                            .or_else(|| {
                                // kept over a restart of this window: the session it had then
                                (since < self.opened)
                                    .then(|| self.claude_ids.get(t).cloned())
                                    .flatten()
                            }),
                        since,
                    ),
                );
                // on start the pane's color wins (unless the session has it already)
                self.color_sync.insert(
                    t.clone(),
                    ColorSync {
                        pending: effective
                            .as_deref()
                            .and_then(claude_color::nearest)
                            .map(String::from),
                        pane_seen: effective.clone(),
                        started: Some(Instant::now()),
                        ..Default::default()
                    },
                );
            }
            let (Some(w), Some(st)) = (self.claude_watch.get(t), self.color_sync.get_mut(t)) else {
                continue;
            };
            let claude_now = w.color();
            if st.typed_at.is_none()
                && w.ready()
                && claude_now.is_some()
                && claude_now == st.pending
            {
                st.pending = None; // the session has that color already
            }
            if w.changes() != st.changes {
                // /color in Claude
                st.changes = w.changes();
                if let Some(c) = claude_now.clone() {
                    let ours = st.typed_at.is_some() && st.pending.as_deref() == Some(c.as_str());
                    st.pending = None;
                    st.typed_at = None;
                    st.entered = false;
                    let same =
                        effective.as_deref().and_then(claude_color::nearest) == Some(c.as_str());
                    if !ours && !same {
                        if let Some(hex) = claude_color::hex_of(&c) {
                            repaint.push((sid.to_string(), pid.to_string(), hex));
                            st.pane_seen = Some(hex.to_string());
                        }
                    }
                }
            } else if effective != st.pane_seen {
                // the pane's color changed here
                st.pane_seen = effective.clone();
                if let Some(n) = effective.as_deref().and_then(claude_color::nearest) {
                    if claude_now.as_deref() != Some(n) {
                        st.pending = Some(n.to_string());
                        st.typed_at = None;
                        st.entered = false;
                    }
                }
            }
            if let Some(n) = st.pending.clone() {
                // a resumed session whose file can't be found (yet): its color is unknown, so typing
                // /color could repeat what it already has. Wait for it, and give up after a while.
                if resuming && !w.ready() {
                    if st
                        .started
                        .is_some_and(|s| s.elapsed() > Duration::from_secs(30))
                    {
                        st.pending = None;
                    }
                    continue;
                }
                let act = &sess.activity;
                // Claude asking something (trust this folder?, a permission): an Enter
                // now would answer it, so wait
                let asking = || {
                    let tail = sess.recent_text(30).to_ascii_lowercase();
                    tail.contains("enter to confirm")
                        || tail.contains("esc to cancel")
                        || tail.contains("trust this folder")
                };
                match st.typed_at {
                    None if act.age() > Duration::from_secs(4)
                        && act.idle_for() > Duration::from_millis(1500)
                        && !sess.line_dirty
                        && !sess.exited()
                        && !asking() =>
                    {
                        sess.write(format!("/color {n}"));
                        st.typed_at = Some(Instant::now());
                    }
                    Some(at) if !st.entered && at.elapsed() > Duration::from_millis(400) => {
                        sess.write("\r");
                        st.entered = true;
                    }
                    // no sign of it in the session: don't try again and again
                    Some(at) if at.elapsed() > Duration::from_secs(15) => {
                        st.pending = None;
                        st.typed_at = None;
                        st.entered = false;
                    }
                    _ => {}
                }
            }
        }
        self.claude_watch
            .retain(|t, _| self.sessions.contains_key(t));
        self.codex_watch
            .retain(|t, _| self.sessions.contains_key(t));
        self.color_sync.retain(|t, _| self.sessions.contains_key(t));
        if !repaint.is_empty() {
            let mut c = self.cfg.clone();
            for (sid, pid, hex) in &repaint {
                if let Some(p) = c
                    .spaces
                    .iter_mut()
                    .find(|s| s.id == *sid)
                    .and_then(|s| s.panes.iter_mut().find(|p| p.id == *pid))
                {
                    p.color = Some(hex.to_string());
                }
            }
            if let Err(e) = self.save_config(c) {
                self.note(
                    format!("Couldn't save the pane's color: {}", e.join("; ")),
                    true,
                );
            }
        }
    }

    /// Claude Code panes: the pane's color and the session's `/color` follow each other.
    /// Claude → pane: the session file says so, the pane's color is saved. Pane → Claude:
    /// `/color <nearest>` is typed in once Claude is idle and nothing is typed on its line.
    /// Which agents are at work and which finished, for their tabs: printing for a second
    /// or more = at work; quiet again after 3+ seconds of work = done, until you type into it.
    pub(crate) fn track_work(&mut self) {
        let now = Instant::now();
        let mut seen = HashSet::new();
        for (t, sess) in &self.sessions {
            let agent = self
                .cfg
                .pane_at(t)
                .is_some_and(|p| p.agent.is_some() || p.kind == PaneKind::Agent);
            if !agent || sess.exited() {
                continue;
            }
            seen.insert(t.clone());
            let act = &sess.activity;
            // a program that reports its own status (OSC 7501) is taken at its word
            if let Some(st) = act.status.lock().ok().and_then(|s| *s) {
                use osc_notify::State;
                match st {
                    State::Working => {
                        self.work.insert(t.clone(), Work::Busy);
                    }
                    State::Done | State::Idle | State::Blocked => {
                        if self.work.get(t) == Some(&Work::Busy) {
                            self.work.insert(t.clone(), Work::Done(act.now()));
                        }
                    }
                }
                if let Some(Work::Done(at)) = self.work.get(t) {
                    if act.input_after(*at) {
                        self.work.remove(t);
                    }
                }
                continue;
            }
            let idle = act.idle_for();
            if idle < Duration::from_millis(1500) && act.age() > Duration::from_secs(2) {
                let since = *self.work_since.entry(t.clone()).or_insert(now);
                if now.duration_since(since) >= Duration::from_secs(1) {
                    self.work.insert(t.clone(), Work::Busy);
                }
            } else if idle >= Duration::from_secs(3) {
                if let Some(since) = self.work_since.remove(t) {
                    let worked = now.duration_since(since).saturating_sub(idle);
                    if worked >= Duration::from_secs(3) {
                        self.work.insert(t.clone(), Work::Done(act.now()));
                    } else if self.work.get(t) == Some(&Work::Busy) {
                        self.work.remove(t);
                    }
                }
            }
            // you typed into it after it finished: no more check
            if let Some(Work::Done(at)) = self.work.get(t) {
                if act.input_after(*at) {
                    self.work.remove(t);
                }
            }
        }
        self.work.retain(|t, _| seen.contains(t));
        self.work_since.retain(|t, _| seen.contains(t));
    }

    /// A phone connected to the phone page (the host says so in `state/phone-seen.json`): a
    /// Windows notification. Over the internet address it comes with a warning, so a use you
    /// didn't make is noticed. Checked every few seconds.
    pub(crate) fn watch_public_phone(&mut self, ctx: &egui::Context) {
        if self
            .public_seen
            .1
            .is_some_and(|at| at.elapsed() < Duration::from_secs(3))
        {
            return;
        }
        self.public_seen.1 = Some(Instant::now());
        let Some(h) = &self.home else { return };
        let Some(v) = std::fs::read_to_string(agentdeck_core::phone::phone_seen_path(&h.dir))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        else {
            return;
        };
        let at = v["at"].as_u64().unwrap_or(0);
        if self.public_seen.0 == 0 {
            // what was there when the window opened is old news
            self.public_seen.0 = at.max(1);
            return;
        }
        if at <= self.public_seen.0 {
            return;
        }
        self.public_seen.0 = at;
        let name = v["name"].as_str().unwrap_or("A phone").to_string();
        let (title, body) = match v["via"].as_str().unwrap_or("") {
            "public" => (
                format!("{name} used the phone page over the internet"),
                "Not you? Turn the internet address off in Settings → Phone and revoke that phone.",
            ),
            "tailscale" => (format!("{name} connected (Tailscale)"), "The phone page"),
            _ => (format!("{name} connected (Wi-Fi)"), "The phone page"),
        };
        if notify::paused() && v["via"].as_str() != Some("public") {
            return;
        }
        let _ = self.tray.toast(ctx, self.hwnd, "", &title, body);
    }
}
