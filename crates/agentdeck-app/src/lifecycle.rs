//! Consoles coming and going: starting and stopping panes, adopting the host's consoles,
//! moving a pane, autostart, the process scan.

use super::*;
use agentdeck_core::model::AgentKind;
use agentdeck_core::setup::Setup;

/// A tab the person closed.
pub(crate) struct ClosedTab {
    target: String,
    what: Reopen,
}

enum Reopen {
    /// A browser tab, at the address it showed.
    Web(String),
    /// A temporary terminal, in its folder.
    Temp(std::path::PathBuf),
    /// A pane of the config.
    Pane,
}

impl App {
    pub(crate) fn start(&mut self, target: &str, autostart_only: bool) {
        // a temporary console has no pane: its shell runs again in the folder it had
        if let Some(dir) = self.temp_consoles.get(target).cloned() {
            if self.sessions.get(target).is_none_or(|s| s.exited()) && self.spawn_temp(target, dir)
            {
                self.stopped_by_you.remove(target);
            }
            return;
        }
        let Ok(t) = target.parse::<Target>() else {
            return;
        };
        let Some(exe) = self.cli.clone() else {
            self.note(
                format!(
                    "{} (the CLI) was not found next to the app or on PATH",
                    agentdeck_core::util::CLI_EXE
                ),
                true,
            );
            return;
        };
        self.scan(true);
        let mut running: HashSet<String> = self.running.keys().cloned().collect();
        running.extend(
            self.sessions
                .iter()
                .filter(|(_, s)| !s.exited())
                .map(|(k, _)| k.clone()),
        );
        let order = match launch::plan_start(&self.cfg, &t, autostart_only, true) {
            Ok(o) => o,
            Err(e) => return self.note(format!("{e:#}"), true),
        };
        // embedded panes: a terminal tab here; the rest: Windows Terminal
        let mut skip = running.clone();
        let mut started = 0;
        let mut last = None;
        for (s, p) in &order {
            let tgt = format!("{s}/{p}");
            if running.contains(&tgt) {
                continue;
            }
            // a browser pane: its tab (on the page it was on, else its own address)
            let web_url = self
                .cfg
                .space(s)
                .and_then(|sp| sp.pane(p))
                .filter(|pn| pn.kind == PaneKind::Web)
                .map(|pn| pn.url.clone().unwrap_or_default());
            if let Some(url) = web_url {
                if !self.web.has(&tgt) {
                    self.web.open(s, &url, Some(&tgt));
                    started += 1;
                }
                skip.insert(tgt.clone());
                last = Some(tgt);
                continue;
            }
            let spec = match launch::resolve(&self.cfg, s, p) {
                Ok(x) => x,
                Err(e) => {
                    self.note(format!("{tgt}: {e:#}"), true);
                    continue;
                }
            };
            // its agent is not on this PC: offer to install it (one that runs over ssh, in WSL
            // or in a container uses the agent installed there)
            let missing = self
                .cfg
                .space(s)
                .and_then(|sp| sp.pane(p))
                .filter(|pn| pn.remote.is_none())
                .and_then(|pn| pn.agent.as_ref())
                .filter(|a| a.program.is_none())
                .and_then(|a| match a.kind {
                    AgentKind::Claude => Some(Setup::Claude),
                    AgentKind::Codex => Some(Setup::Codex),
                    AgentKind::OllamaClaude => Some(Setup::Ollama),
                    _ => None,
                })
                .is_some_and(|a| a.installed().is_none());
            if missing {
                self.agent_setup.show_card();
                skip.insert(tgt.clone());
                continue;
            }
            if spec.open_in != OpenIn::Embedded {
                continue;
            }
            skip.insert(tgt.clone());
            if !spec.cwd.is_dir() {
                self.note(
                    format!("{tgt}: folder {} does not exist", spec.cwd.display()),
                    true,
                );
                continue;
            }
            if let Some(h) = &self.home {
                let _ = std::fs::remove_file(h.ready_marker(&tgt));
            }
            self.ready_marked.remove(&tgt);
            let mut args = vec!["exec-pane".to_string(), tgt.clone()];
            // a Claude pane without its own `resume` picks up the session it had last, on
            // every start (not only after a reboot): by the session's name when it has a
            // unique one, else by id
            let resume = self
                .resume_next
                .remove(&tgt)
                .or_else(|| self.last_claude_session(s, p));
            match resume {
                Some(id) => {
                    args.extend([
                        "--resume".to_string(),
                        agentdeck_core::discover::claude_resume_arg(&id),
                    ]);
                    self.resumed.insert(tgt.clone(), id);
                }
                None => {
                    self.resumed.remove(&tgt);
                }
            }
            // in the background host when on (falls back to a console in this window)
            let hosted = match (&self.home, self.cfg.settings.background_consoles) {
                (Some(h), true) => match terminal::Session::hosted(
                    &self.ctx,
                    &h.dir,
                    &tgt,
                    Some((&exe, &args, &spec.cwd)),
                ) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        agentdeck_core::log::write(
                            &h.dir,
                            "window",
                            &format!("{tgt}: console host unavailable, using the window: {e:#}"),
                        );
                        None
                    }
                },
                _ => None,
            };
            let spawned = match hosted {
                Some(s) => Ok(s),
                None => terminal::Session::spawn(
                    &self.ctx,
                    &tgt,
                    &exe,
                    &args,
                    &spec.cwd,
                    Default::default(),
                ),
            };
            match spawned {
                Ok(sess) => {
                    self.sessions.insert(tgt.clone(), sess);
                    // a stop still waiting was for the run before: it must not close this one
                    self.pending_kills.retain(|(k, _)| *k != tgt);
                    self.pending_nudges.retain(|(k, _)| *k != tgt);
                    self.remember_login(&tgt, &spec.env);
                    // a fresh run: its end and errors get reported again
                    self.exit_seen.remove(&tgt);
                    self.crash_seen.remove(&tgt);
                    self.stopped_by_you.remove(&tgt);
                    self.ended_kept.remove(&tgt);
                    self.attention.remove(&tgt);
                    self.agent_notified.remove(&tgt);
                    started += 1;
                    last = Some(tgt.clone());
                }
                Err(e) => self.note(format!("{tgt}: could not open a terminal: {e:#}"), true),
            }
        }
        let wt = match launch::start(&self.cfg, &t, autostart_only, true, &skip, &exe, false) {
            Ok(w) => w.iter().map(|w| w.panes.len()).sum(),
            Err(e) => {
                self.note(format!("{e:#}"), true);
                0
            }
        };
        if let Some(l) = last {
            // show the terminal of what was asked for (or the last one started)
            let show = if t.pane.is_some()
                && (self.sessions.contains_key(target) || self.web.has(target))
            {
                target.to_string()
            } else {
                l
            };
            self.tabs.insert(t.space.clone(), Some(show));
        }
        match (started, wt) {
            (0, 0) => self.note(format!("{target}: already running"), false),
            (e, 0) => self.note(format!("started {e} pane(s) of {target}"), false),
            (0, w) => self.note(
                format!("started {w} pane(s) of {target} in Windows Terminal"),
                false,
            ),
            (e, w) => self.note(
                format!("started {e} pane(s) here and {w} in Windows Terminal"),
                false,
            ),
        }
        self.last_scan = Instant::now() - Duration::from_millis(1000); // rescan soon
    }

    /// Stop a pane or a whole space. Terminals inside the window get Ctrl+C first (per
    /// the pane's stop_signal) and are force-killed after stop_timeout.
    pub(crate) fn stop(&mut self, target: &str) {
        self.stop_how(target, false)
    }

    /// `force`: close right away, without Ctrl+C. Either way it was asked for: not a crash.
    pub(crate) fn stop_how(&mut self, target: &str, force: bool) {
        let targets: Vec<String> = if target.contains('/') {
            vec![target.to_string()]
        } else {
            self.cfg
                .space(target)
                .map(|s| {
                    s.panes
                        .iter()
                        .map(|p| format!("{}/{}", s.id, p.id))
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut killed = 0;
        let mut asked = 0;
        for t in targets {
            // a browser pane's tab just closes
            if self.web.has(&t) {
                self.web.close(&t);
                killed += 1;
                continue;
            }
            // one that had failed stays as it is, saying why; only a running one was
            // stopped by the person
            if self.crash_seen.contains(&t) {
                self.ended_kept.insert(t.clone());
            } else if self.sessions.get(&t).is_some_and(|s| !s.exited()) {
                self.stopped_by_you.insert(t.clone());
            }
            // a temporary console runs only in this window: there is no process to look for
            if self.temp_consoles.contains_key(&t) {
                if let Some(s) = self.sessions.get(&t).filter(|s| !s.exited()) {
                    s.kill();
                    killed += 1;
                }
                continue;
            }
            let pane = self.cfg.pane_at(&t).cloned();
            let gentle = !force && pane.as_ref().is_some_and(|p| p.stops_with_ctrl_c());
            match self.sessions.get(&t) {
                // (one that already failed only waits for Enter: nothing to ask politely)
                Some(sess) if !sess.exited() && gentle && crate::crash_code(sess).is_none() => {
                    sess.write(vec![0x03]);
                    let agent = pane.as_ref().is_some_and(|p| p.agent.is_some());
                    let wait = pane
                        .and_then(|p| util::parse_duration(&p.startup.stop_timeout).ok())
                        .unwrap_or(Duration::from_secs(10));
                    if agent {
                        self.pending_nudges
                            .push((t.clone(), Instant::now() + Duration::from_secs(1)));
                    }
                    self.pending_kills.push((t, Instant::now() + wait));
                    asked += 1;
                }
                _ => {
                    if let Some(l) = &mut self.live {
                        killed += l.stop(&t);
                    }
                }
            }
        }
        if asked > 0 {
            self.note(
                format!("asked {asked} pane(s) of {target} to stop (Ctrl+C)"),
                false,
            );
        } else {
            self.note(format!("stopped {target} ({killed} process(es))"), false);
        }
        self.scan(true);
    }

    /// A tab being closed (×, a moved or deleted pane): don't make it wait like a Stop does. A
    /// second Ctrl+C after a second (agents and many CLIs want two; a batch file's "Terminate
    /// batch job (Y/N)?" gets its Y), then closed after 3 s, unless the pane sets its own stop
    /// timeout. Many programs stop their work on Ctrl+C but leave their shell running.
    /// Keep what is needed to open `t` again, called as the person closes its tab.
    pub(crate) fn remember_closed(&mut self, t: &str) {
        let what = if let Some(w) = self.web.tabs.get(t) {
            Reopen::Web(w.url.clone())
        } else if let Some(dir) = self.temp_consoles.get(t) {
            Reopen::Temp(dir.clone())
        } else {
            Reopen::Pane
        };
        self.closed_tabs.retain(|c| c.target != t);
        self.closed_tabs.push(ClosedTab {
            target: t.to_string(),
            what,
        });
        if self.closed_tabs.len() > 20 {
            self.closed_tabs.remove(0);
        }
    }

    /// Open the last closed tab again and show it. A console starts again; one whose pane or
    /// space is gone is passed over.
    pub(crate) fn reopen_tab(&mut self) {
        while let Some(c) = self.closed_tabs.pop() {
            let t = c.target.clone();
            let sid = t.split('/').next().unwrap_or_default().to_string();
            if self.cfg.space(&sid).is_none() {
                continue;
            }
            // still being stopped: it can be opened again once it has closed
            if self.close_when_done.contains(&t) {
                self.note("That tab is still closing. Try again in a moment.", false);
                self.closed_tabs.push(c);
                return;
            }
            // already open again
            if self.sessions.contains_key(&t) || self.web.has(&t) {
                continue;
            }
            match c.what {
                Reopen::Web(url) => {
                    self.web.open(&sid, &url, Some(&t));
                    self.save_ui_state();
                }
                Reopen::Temp(dir) => {
                    if !self.spawn_temp(&t, dir) {
                        return;
                    }
                }
                Reopen::Pane => {
                    if self.cfg.pane_at(&t).is_none() {
                        continue;
                    }
                    self.start(&t, false);
                }
            }
            self.select(&sid);
            self.tabs.insert(sid, Some(t));
            return;
        }
    }

    pub(crate) fn hurry_close(&mut self, t: &str) {
        let own_timeout = self.cfg.pane_at(t).is_some_and(|p| {
            let s = p.startup.stop_timeout.trim();
            !s.is_empty() && s != "10s"
        });
        let now = Instant::now();
        // the second Ctrl+C is for one that was asked with a first one
        if self.pending_kills.iter().any(|(k, _)| k == t)
            && !self.pending_nudges.iter().any(|(k, _)| k == t)
        {
            self.pending_nudges
                .push((t.to_string(), now + Duration::from_secs(1)));
        }
        if !own_timeout {
            for (k, at) in self.pending_kills.iter_mut() {
                if k == t {
                    *at = (*at).min(now + Duration::from_secs(3));
                }
            }
        }
    }

    /// Close a tab being closed right away ("Close now" on its veil).
    pub(crate) fn close_now(&mut self, t: &str) {
        self.pending_kills.retain(|(k, _)| k != t);
        self.pending_nudges.retain(|(k, _)| k != t);
        if self.sessions.get(t).is_some_and(|s| !s.exited()) {
            if let Some(l) = &mut self.live {
                l.stop(t);
            }
        }
    }

    /// Force-kill embedded panes that ignored Ctrl+C; write ready markers; take CLI requests.
    pub(crate) fn tick_sessions(&mut self) {
        self.tick_restarting();
        let now = Instant::now();
        let due: Vec<String> = self
            .pending_kills
            .iter()
            .filter(|(_, at)| *at <= now)
            .map(|(t, _)| t.clone())
            .collect();
        self.pending_kills.retain(|(_, at)| *at > now);
        for t in due {
            if self.sessions.get(&t).is_some_and(|s| !s.exited()) {
                if let Some(l) = &mut self.live {
                    l.stop(&t);
                }
                self.note(format!("{t} didn't stop after Ctrl+C: closed it"), false);
            }
        }
        let nudge: Vec<String> = self
            .pending_nudges
            .iter()
            .filter(|(_, at)| *at <= now)
            .map(|(t, _)| t.clone())
            .collect();
        self.pending_nudges.retain(|(_, at)| *at > now);
        for t in nudge {
            if let Some(s) = self.sessions.get(&t).filter(|s| !s.exited()) {
                // cmd asks before ending a batch file (npm, yarn… on Windows): answer it
                if s.recent_text(3)
                    .trim_end()
                    .ends_with("Terminate batch job (Y/N)?")
                {
                    s.write(b"Y\r".to_vec());
                } else {
                    s.write(vec![0x03]);
                }
            }
        }
        if self.last_ready_check.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_ready_check = Instant::now();
        let Some(h) = self.home.clone() else { return };
        let mut bad: Vec<String> = Vec::new();
        for (t, sess) in &self.sessions {
            if self.ready_marked.contains(t) {
                continue;
            }
            let Some(pat) = self
                .cfg
                .pane_at(t)
                .and_then(|p| p.startup.ready.as_ref())
                .and_then(|r| r.output.clone())
            else {
                continue;
            };
            // made once per pattern (it was made again every second); a bad one is said once
            let re = self
                .ready_re
                .borrow_mut()
                .entry(pat.clone())
                .or_insert_with(|| match regex::Regex::new(&pat) {
                    Ok(r) => Some(r),
                    Err(e) => {
                        bad.push(format!(
                            "{t}: its ready pattern isn't valid ({e}): it never counts as ready"
                        ));
                        None
                    }
                })
                .clone();
            let Some(re) = re else {
                continue;
            };
            if re.is_match(&crate::console_state::program_output(
                &sess.recent_lines(300),
            )) {
                let _ = std::fs::create_dir_all(h.ready_dir());
                let _ = std::fs::write(h.ready_marker(t), "ready\n");
                self.ready_marked.insert(t.clone());
            }
        }
        for b in bad {
            self.note(b, true);
        }
        let requests = h.take_requests();
        // a command may have changed the config just before asking (`machine open` makes the
        // pane it asks to start): read it before acting, not at the next look at the file
        if !requests.is_empty() {
            self.last_file_check = Instant::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or(self.last_file_check);
            self.watch_file();
        }
        for req in requests {
            match req {
                store::Request::Start {
                    target,
                    autostart_only,
                } => self.start(&target, autostart_only),
                store::Request::Stop { target, force } => self.stop_how(&target, force),
                store::Request::Restart { target } => self.restart_tab(&target),
                store::Request::Usage => write_state(&h.dir, "usage.json", &self.usage_report()),
                store::Request::Split {
                    space,
                    columns,
                    widths,
                    heights,
                } => self.split_asked(&space, columns, &widths, &heights),
                store::Request::PopOut { target } => {
                    if self.sessions.contains_key(&target) {
                        self.popped.insert(target);
                    }
                }
                store::Request::AgentSetup {
                    agent,
                    method,
                    sign_in,
                } => self.agent_setup_asked(&agent, method.as_deref(), sign_in),
                store::Request::Show { target } => self.open_editor_for(&target),
                store::Request::BrowserOpen {
                    space,
                    url,
                    id,
                    show,
                } => {
                    if self.cfg.space(&space).is_some() {
                        let id = self.web.open(&space, &url, id.as_deref());
                        if show || self.tabs.get(&space).cloned().flatten().is_none() {
                            self.tabs.insert(space.clone(), Some(id.clone()));
                        }
                        self.ensure_web_pane(&id);
                        self.save_ui_state();
                    }
                }
                store::Request::BrowserClose { id } => {
                    self.web.close(&id);
                    self.save_ui_state();
                }
                store::Request::Snapshot { target, lines } => {
                    if let Some(sess) = self.sessions.get(&target) {
                        let path = h.output_snapshot(&target);
                        if let Some(d) = path.parent() {
                            let _ = std::fs::create_dir_all(d);
                        }
                        let text = sess.recent_text(lines);
                        let tmp = path.with_extension("tmp");
                        if std::fs::write(
                            &tmp,
                            text.lines()
                                .map(str::trim_end)
                                .collect::<Vec<_>>()
                                .join("\n"),
                        )
                        .is_ok()
                        {
                            let _ = std::fs::rename(&tmp, &path);
                        }
                    }
                }
            }
        }
    }

    /// Consoles the host runs that have no tab here (started with `agentdeck console start`,
    /// or by an agent): open a tab for each, every couple of seconds. A tab whose console
    /// ended and was started again from outside switches to the new one.
    pub(crate) fn adopt_consoles(&mut self) {
        if self.adopt_at.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.adopt_at = Instant::now();
        self.save_open();
        let Some(h) = self.home.clone() else { return };
        self.link_down = self
            .running
            .keys()
            .filter(|t| h.link_down_marker(t).is_some_and(|m| m.exists()))
            .cloned()
            .collect();
        let listed = self
            .host_listed
            .lock()
            .map(|l| l.clone())
            .unwrap_or_default();
        for c in &listed {
            if let Some(at) = SystemTime::now().checked_sub(Duration::from_millis(c.age_ms)) {
                // keep the first answer: later ones only differ by rounding
                let e = self.console_started.entry(c.target.clone()).or_insert(at);
                if c.age_ms < 5_000 {
                    *e = at; // started again
                }
            }
        }
        // tabs whose connection broke: back to the console if it still runs, else ended
        let lost: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.lost())
            .map(|(t, _)| t.clone())
            .collect();
        self.elsewhere.retain(|t, _| lost.contains(t));
        for t in lost {
            match listed.iter().find(|c| c.target == t) {
                // another terminal watches it now: wait until it lets go
                Some(c) if c.exit.is_none() && c.shown => {
                    self.elsewhere.entry(t).or_insert_with(Instant::now);
                }
                Some(c) if c.exit.is_none() => {
                    match terminal::Session::hosted(&self.ctx, &h.dir, &t, None) {
                        Ok(mut sess) => {
                            sess.want_focus = false;
                            if let Some(old) = self.sessions.get(&t) {
                                sess.cwd = old.cwd.clone();
                            }
                            self.sessions.insert(t.clone(), sess);
                            self.note(format!("{t}: lost its console, connected again"), false);
                        }
                        Err(e) => self.note(format!("{t}: {e:#}"), true),
                    }
                }
                _ => {
                    if let Some(s) = self.sessions.get(&t) {
                        s.mark_ended();
                    }
                }
            }
        }
        for c in listed {
            let restarted =
                c.exit.is_none() && self.sessions.get(&c.target).is_some_and(|s| s.exited());
            if c.shown || (self.sessions.contains_key(&c.target) && !restarted) {
                continue;
            }
            match terminal::Session::hosted(&self.ctx, &h.dir, &c.target, None) {
                Ok(mut sess) => {
                    sess.want_focus = false;
                    self.sessions.insert(c.target.clone(), sess);
                    self.exit_seen.remove(&c.target);
                    self.crash_seen.remove(&c.target);
                    self.ended_kept.remove(&c.target);
                    if c.exit.is_none() {
                        self.stopped_by_you.remove(&c.target);
                    }
                    self.attention.remove(&c.target);
                    self.agent_notified.remove(&c.target);
                    self.work.remove(&c.target);
                    // one just started has nothing old on its screen: if it fails at once,
                    // that is news
                    if Duration::from_millis(c.age_ms) > QUIET_AFTER_PICKUP {
                        self.quiet_until
                            .insert(c.target.clone(), Instant::now() + QUIET_AFTER_PICKUP);
                    }
                    if c.exit.is_some() {
                        // it had ended already (while the window was closed, or stopped by
                        // the person before a restart): its tab comes back to show why, but
                        // its end isn't news, so it doesn't ask for a look
                        self.exit_seen.insert(c.target.clone());
                        self.crash_seen.insert(c.target.clone());
                        self.ended_kept.insert(c.target.clone());
                        self.note(
                            format!("{}: ended earlier, its tab is back", c.target),
                            false,
                        );
                    } else {
                        self.note(
                            format!(
                                "{}: {} from the command line",
                                c.target,
                                if restarted { "restarted" } else { "started" }
                            ),
                            false,
                        );
                    }
                }
                Err(e) => self.note(format!("{}: {e:#}", c.target), true),
            }
        }
    }

    /// Move a pane (a tab's console) to another space: its definition goes to the other space and
    /// the console, if it was running, is stopped and started again there.
    pub(crate) fn move_console(&mut self, t: &str, to: &str) {
        let Some((from, pane)) = t.split_once('/') else {
            return;
        };
        let mut c = self.cfg.clone();
        let id = match c.move_pane(from, pane, to) {
            Ok(id) => id,
            Err(e) => {
                self.note(e, true);
                return;
            }
        };
        let was_running = self.running.contains_key(t);
        // what belongs to the pane goes with it (saving forgets the old name's)
        let carried = (
            self.claude_ids.get(t).cloned(),
            self.font_zoom.get(t).copied(),
        );
        if self.save_config(c).is_err() {
            return; // the reasons are shown
        }
        let new_t = format!("{to}/{id}");
        if let Some(sid) = carried.0 {
            self.claude_ids.insert(new_t.clone(), sid);
            if let Some(h) = &self.home {
                write_state(
                    &h.dir,
                    "claude_sessions.json",
                    &serde_json::to_value(&self.claude_ids).unwrap_or_default(),
                );
            }
        }
        if let Some(z) = carried.1 {
            self.font_zoom.insert(new_t, z);
        }
        if was_running {
            self.stop(t);
            self.close_when_done.insert(t.to_string());
            self.hurry_close(t);
        } else if self.sessions.contains_key(t) {
            self.close_tab(t);
        }
        // nothing in the old space may keep pointing at the old name: its own window, its place
        // in a split, its tab, typing into several consoles
        self.popped.remove(t);
        if let Some(l) = self.splits.get_mut(from) {
            split::remove(l, t);
            if split::count(l) < 2 {
                self.splits.remove(from);
            }
        }
        if self.tabs.get(from).cloned().flatten().as_deref() == Some(t) {
            self.tabs.insert(from.to_string(), None);
        }
        if let Some(b) = self.broadcast.get_mut(from) {
            b.remove(t);
        }
        let new = format!("{to}/{id}");
        self.select(to);
        if was_running {
            self.start(&new, false);
        }
        self.note(format!("moved to {to}"), false);
    }

    /// App-level autostart, once, after the configured delay.
    pub(crate) fn run_autostart(&mut self) {
        // consoles open when the PC restarted come back whatever starts with the app
        self.reopen_consoles();
        match self.cfg.settings.startup.on_app_start {
            OnAppStart::Nothing => {}
            OnAppStart::Restore => {
                let targets = std::mem::take(&mut self.restore_targets);
                for t in &targets {
                    let exists = self.cfg.pane_at(t).is_some();
                    if exists {
                        self.start(t, false);
                    }
                }
                if !targets.is_empty() {
                    self.note(format!("restored {} pane(s)", targets.len()), false);
                }
            }
            OnAppStart::Autostart => {
                let mut skipped = Vec::new();
                for d in autostart::plan(&self.cfg) {
                    if d.start {
                        let wait = self
                            .cfg
                            .space(&d.space)
                            .and_then(|s| util::parse_duration(&s.startup.delay).ok())
                            .unwrap_or_default();
                        if wait.is_zero() {
                            self.start(&d.space, true);
                        } else {
                            self.delayed_spaces.push((Instant::now() + wait, d.space));
                        }
                    } else {
                        skipped.push(format!("{} ({})", d.space, d.reason));
                    }
                }
                if !skipped.is_empty() {
                    self.note(format!("not autostarted: {}", skipped.join(", ")), false);
                }
            }
        }
    }

    /// Start the autostarted spaces whose own delay is over.
    pub(crate) fn start_delayed_spaces(&mut self) {
        let now = Instant::now();
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.delayed_spaces)
            .into_iter()
            .partition(|(at, _)| *at <= now);
        self.delayed_spaces = later;
        for (_, space) in due {
            if self.cfg.space(&space).is_some() {
                self.start(&space, true);
            }
        }
    }

    /// Open again the consoles that were open when the PC restarted; Claude panes resume
    /// the session they had.
    pub(crate) fn reopen_consoles(&mut self) {
        let list = std::mem::take(&mut self.reopen);
        let mut n = 0;
        for t in &list {
            if self.cfg.pane_at(t).is_none() || self.sessions.get(t).is_some_and(|s| !s.exited()) {
                continue;
            }
            // start() resumes the session it had, when that was ever saved
            self.start(t, false);
            n += 1;
        }
        if n > 0 {
            self.note(
                format!("opened {n} console(s) again, as before the restart"),
                false,
            );
        }
    }

    /// Keep state/last_run.json (consoles open) and state/claude_sessions.json current.
    pub(crate) fn save_open(&mut self) {
        let Some(h) = self.home.clone() else { return };
        if self.stopped_by_you != self.stopped_saved {
            let names: std::collections::BTreeSet<&String> = self.stopped_by_you.iter().collect();
            write_state(&h.dir, "stopped.json", &serde_json::json!(names));
            self.stopped_saved = self.stopped_by_you.clone();
        }
        // when each console was first seen ended: one that ended moments ago still counts
        // as open (a PC shutting down ends the consoles before the window)
        let now = Instant::now();
        for (t, s) in &self.sessions {
            if s.exited() {
                self.ended_at.entry(t.clone()).or_insert(now);
            } else {
                self.ended_at.remove(t);
            }
        }
        self.ended_at.retain(|t, _| self.sessions.contains_key(t));
        let mut open: Vec<String> = self
            .sessions
            .iter()
            .filter(|(t, _)| !self.temp_consoles.contains_key(*t))
            .filter(|(t, s)| {
                !s.exited()
                    || self
                        .ended_at
                        .get(*t)
                        .is_some_and(|at| at.elapsed() < Duration::from_secs(20))
            })
            .map(|(t, _)| t.clone())
            .collect();
        open.sort();
        if open != self.open_saved {
            write_state(
                &h.dir,
                "last_run.json",
                &serde_json::json!({ "clean": false, "consoles": open }),
            );
            self.open_saved = open;
        }
        let mut changed = false;
        for (t, w) in &self.claude_watch {
            // what Claude itself told its status line in this console wins over the guess
            // from the newest file in the folder (two Claudes in one folder, /clear, /resume)
            let told = self.console_started.get(t).and_then(|started| {
                let since = started.checked_sub(Duration::from_secs(5))?;
                h.console_session(t).filter(|(_, at)| *at >= since)
            });
            if let Some((id, _)) = &told {
                w.prefer(id);
            }
            if let Some(id) = told.map(|(id, _)| id).or_else(|| w.session()) {
                if self.claude_ids.get(t) != Some(&id) {
                    self.claude_ids.insert(t.clone(), id);
                    changed = true;
                }
            }
        }
        if changed {
            write_state(
                &h.dir,
                "claude_sessions.json",
                &serde_json::to_value(&self.claude_ids).unwrap_or_default(),
            );
        }
    }

    /// The process scan, off the window's thread: it reads every process of the PC, which took
    /// tens of milliseconds every 1.5 seconds on the thread that draws. It hands over a snapshot
    /// only when something changed, and only then asks for a frame.
    pub(crate) fn start_scanner(&self, ctx: &egui::Context) {
        // the console host's list, every 2 seconds
        if let Some(home) = self.home.as_ref().map(|h| h.dir.clone()) {
            let listed = self.host_listed.clone();
            std::thread::Builder::new()
                .name("console host list".into())
                .spawn(move || loop {
                    let l = agentdeck_core::console::list(&home);
                    if let Ok(mut s) = listed.lock() {
                        *s = l;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                })
                .ok();
        }
        let slot = self.scanned.clone();
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("process scan".into())
            .spawn(move || {
                let Ok(mut live) = Live::new() else { return };
                let mut last: Option<BTreeMap<String, PaneLive>> = None;
                loop {
                    let now = live.scan();
                    let changed = last.as_ref().is_none_or(|l| {
                        l.len() != now.len()
                            || l.iter().zip(now.iter()).any(|((ka, a), (kb, b))| {
                                ka != kb
                                    || a.state != b.state
                                    || a.supervisor_pid != b.supervisor_pid
                                    || a.child_pids != b.child_pids
                            })
                    });
                    if changed {
                        if let Ok(mut s) = slot.lock() {
                            *s = Some(now.clone());
                        }
                        ctx.request_repaint();
                        last = Some(now);
                    }
                    std::thread::sleep(Duration::from_millis(1500));
                }
            })
            .ok();
    }

    /// What runs (the exec-pane supervisors and their programs). Every frame: the background
    /// scan's snapshot when it changed. `force`: scan now, on this thread (after a start or a
    /// stop the window must see it at once; rare).
    pub(crate) fn scan(&mut self, force: bool) {
        if force {
            self.last_scan = Instant::now();
            if let Some(l) = &mut self.live {
                self.running = l.scan();
            }
        } else if let Some(m) = self.scanned.lock().ok().and_then(|mut s| s.take()) {
            self.running = m;
        } else {
            return;
        }
        // remember for on_app_start = "restore" (not before restore has run), when it changed
        if self.pending_autostart.is_none() {
            let keys: Vec<String> = self.running.keys().cloned().collect();
            if keys != self.running_saved {
                if let Some(h) = &self.home {
                    let _ = h.save_running(&keys);
                }
                self.running_saved = keys;
            }
        }
    }
}
