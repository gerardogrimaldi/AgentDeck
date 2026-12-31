//! Validation: everything that serde can't check by itself.
//! Returns every problem found, each with a path like `spaces[my-game].panes[api].startup.delay`.

use crate::model::*;
use crate::util::{is_color, is_slug, parse_duration};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Problem {
    pub path: String,
    pub message: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

struct V {
    problems: Vec<Problem>,
}

impl V {
    fn err(&mut self, path: impl Into<String>, msg: impl Into<String>) {
        self.problems.push(Problem {
            path: path.into(),
            message: msg.into(),
        });
    }
    fn dur(&mut self, path: String, s: &str) {
        if let Err(e) = parse_duration(s) {
            self.err(path, e);
        }
    }
    fn color(&mut self, path: String, c: &Option<String>) {
        if let Some(c) = c {
            if !is_color(c) {
                self.err(
                    path,
                    format!("'{c}' is not a color (use #RRGGBB or #RRGGBBAA)"),
                );
            }
        }
    }
}

pub fn validate(cfg: &Config) -> Vec<Problem> {
    let mut v = V {
        problems: Vec::new(),
    };

    if cfg.version != CONFIG_VERSION {
        v.err(
            "version",
            format!(
                "unsupported version {} (this build reads {CONFIG_VERSION})",
                cfg.version
            ),
        );
    }

    let st = &cfg.settings.startup;
    v.dur("settings.startup.startup_delay".into(), &st.startup_delay);
    if st.max_parallel_starts == 0 {
        v.err("settings.startup.max_parallel_starts", "must be at least 1");
    }

    let mut ids = HashSet::new();
    for m in &cfg.machines {
        let at = format!("machines[{}]", m.id);
        if !is_slug(&m.id) {
            v.err(format!("{at}.id"), "lowercase letters, digits, '-' and '_'");
        }
        if !ids.insert(m.id.as_str()) {
            v.err(format!("{at}.id"), "two machines with this id");
        }
        let ssh = m.ssh.trim();
        if ssh.is_empty() || ssh.contains(char::is_whitespace) || ssh.starts_with('-') {
            v.err(
                format!("{at}.ssh"),
                "a host like user@host, or a name from your ssh config",
            );
        }
        if m.port == Some(0) {
            v.err(format!("{at}.port"), "not a port");
        }
        for (key, value) in [("identity", &m.identity), ("dir", &m.dir)] {
            if value
                .as_deref()
                .is_some_and(|x| x.chars().any(char::is_control))
            {
                v.err(format!("{at}.{key}"), "must be one line of text");
            }
        }
    }

    for (path, msg) in crate::shortcuts::problems(&cfg.settings.shortcuts) {
        v.err(path, msg);
    }
    if cfg.settings.quick_add.len() > 12 {
        v.err("settings.quick_add", "at most 12 entries");
    }
    for (i, q) in cfg.settings.quick_add.iter().enumerate() {
        let at = |f: &str| format!("settings.quick_add[{i}].{f}");
        if q.label.trim().is_empty() {
            v.err(at("label"), "give the entry a name");
        }
        if let Some(icon) = q.icon.as_deref().filter(|s| !s.is_empty()) {
            if !crate::model::QUICK_ICONS.contains(&icon) {
                v.err(
                    at("icon"),
                    format!(
                        "unknown icon '{icon}' (use {})",
                        crate::model::QUICK_ICONS.join(", ")
                    ),
                );
            }
        }
        match q.kind {
            crate::model::QuickKind::Command if q.command.is_empty() => {
                v.err(at("command"), "a command entry needs a program to run");
            }
            crate::model::QuickKind::Ssh => match q.ssh.as_deref().map(str::trim) {
                None | Some("") => v.err(at("ssh"), "an ssh entry needs the machine"),
                Some(h) if h.starts_with('-') => {
                    v.err(at("ssh"), "the machine cannot start with -")
                }
                _ => {}
            },
            _ => {}
        }
    }

    let ph = &cfg.settings.phone;
    if ph.port < 1024 {
        v.err("settings.phone.port", "use a port from 1024 up");
    }
    if ph.port == u16::MAX {
        // the internet address (Funnel) listens on the next port
        v.err("settings.phone.port", "use a port up to 65534");
    }
    for (i, a) in ph.bind.iter().enumerate() {
        if a.parse::<std::net::IpAddr>().is_err() {
            v.err(
                format!("settings.phone.bind[{i}]"),
                format!("'{a}' is not an IP address"),
            );
        }
    }

    for (name, vars) in &cfg.profiles {
        if !is_slug(name) {
            v.err(
                format!("profiles.{name}"),
                "profile names must be slugs (a-z 0-9 - _)",
            );
        }
        for k in vars.keys() {
            if k.is_empty() || k.contains('=') {
                v.err(
                    format!("profiles.{name}.{k}"),
                    "invalid environment variable name",
                );
            }
        }
    }

    let mut space_ids = HashSet::new();
    for s in &cfg.spaces {
        let sp = format!("spaces[{}]", s.id);
        if !is_slug(&s.id) {
            v.err(&sp, "id must be a slug: lowercase a-z, 0-9, '-' or '_'");
        }
        if !space_ids.insert(s.id.as_str()) {
            v.err(&sp, "duplicate space id");
        }
        if let Some(f) = s.font_size {
            if !(6.0..=40.0).contains(&f) {
                v.err(format!("{sp}.font_size"), "must be between 6 and 40");
            }
        }
        v.color(format!("{sp}.color"), &s.color);
        if let Some(pr) = &s.profile {
            if !cfg.profiles.contains_key(pr) {
                v.err(format!("{sp}.profile"), format!("no profile named '{pr}'"));
            }
        }
        if let Some(g) = &s.git_identity {
            let one_line = |x: &Option<String>| {
                x.as_deref()
                    .is_none_or(|t| !t.chars().any(char::is_control))
            };
            for (field, val) in [
                ("name", &g.name),
                ("email", &g.email),
                ("ssh_key", &g.ssh_key),
                ("gh_config", &g.gh_config),
            ] {
                if !one_line(val) {
                    v.err(
                        format!("{sp}.git_identity.{field}"),
                        "must be one line of text",
                    );
                }
            }
            if let Some(m) = g.email.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
                let ok = m.split_once('@').is_some_and(|(a, b)| {
                    !a.is_empty() && b.contains('.') && !m.contains(char::is_whitespace)
                });
                if !ok {
                    v.err(format!("{sp}.git_identity.email"), "not an email address");
                }
            }
        }
        v.dur(format!("{sp}.startup.delay"), &s.startup.delay);
        if let Some(w) = &s.startup.when {
            for d in &w.days {
                if !["mon", "tue", "wed", "thu", "fri", "sat", "sun"].contains(&d.as_str()) {
                    v.err(
                        format!("{sp}.startup.when.days"),
                        format!("'{d}' is not mon..sun"),
                    );
                }
            }
            if let Some(h) = &w.hours {
                if parse_hours(h).is_none() {
                    v.err(
                        format!("{sp}.startup.when.hours"),
                        format!("'{h}' is not HH:MM-HH:MM"),
                    );
                }
            }
        }

        let mut pane_ids = HashSet::new();
        for p in &s.panes {
            let pp = format!("{sp}.panes[{}]", p.id);
            if !is_slug(&p.id) {
                v.err(&pp, "id must be a slug: lowercase a-z, 0-9, '-' or '_'");
            }
            if !pane_ids.insert(p.id.as_str()) {
                v.err(&pp, "duplicate pane id in this space");
            }
            v.color(format!("{pp}.color"), &p.color);
            if let Some(f) = p.font_size {
                if !(6.0..=40.0).contains(&f) {
                    v.err(format!("{pp}.font_size"), "must be between 6 and 40");
                }
            }
            validate_pane(&mut v, cfg, s, p, &pp);
        }
    }

    // dependency cycles (across spaces too)
    if v.problems.is_empty() {
        if let Some(cycle) = find_cycle(cfg) {
            v.err(
                "startup.depends_on",
                format!("dependency cycle: {}", cycle.join(" → ")),
            );
        }
    }

    v.problems
}

fn validate_forward(v: &mut V, cfg: &Config, s: &Space, p: &Pane, pp: &str, f: &Forward) {
    let at = format!("{pp}.forward");
    if p.command.is_some() || p.agent.is_some() || p.remote.is_some() {
        v.err(
            &at,
            "a port forward makes its own command: no `command`, `agent` or `remote` with it",
        );
    }
    let ssh = f.ssh.trim();
    if ssh.is_empty() || ssh.contains(char::is_whitespace) || ssh.starts_with('-') {
        v.err(
            format!("{at}.ssh"),
            "a host like user@host, or a name from your ssh config",
        );
    }
    if f.local < 1024 {
        v.err(format!("{at}.local"), "use a port from 1024 up");
    }
    if f.target().is_none() {
        v.err(
            format!("{at}.remote"),
            "like localhost:5173, or just the port",
        );
    }
    if f.port == Some(0) {
        v.err(format!("{at}.port"), "not a port");
    }
    if f.identity
        .as_deref()
        .is_some_and(|i| i.chars().any(char::is_control))
    {
        v.err(format!("{at}.identity"), "must be one line of text");
    }
    // one program can only listen on a port: no two forwards on the same port of this PC
    for other in &cfg.spaces {
        for q in &other.panes {
            if let Some(g) = &q.forward {
                let before = (other.id.as_str(), q.id.as_str()) < (s.id.as_str(), p.id.as_str());
                if g.local == f.local && before {
                    v.err(
                        format!("{at}.local"),
                        format!(
                            "port {} is already forwarded by {}/{}",
                            f.local, other.id, q.id
                        ),
                    );
                }
            }
        }
    }
}

fn validate_pane(v: &mut V, cfg: &Config, s: &Space, p: &Pane, pp: &str) {
    // a browser pane: a page, nothing to run
    if p.kind == PaneKind::Web {
        if p.url.as_deref().is_none_or(|u| u.trim().is_empty()) {
            v.err(
                format!("{pp}.url"),
                "a web pane needs `url` (the page it opens)",
            );
        }
        if p.command.is_some() || p.agent.is_some() || p.remote.is_some() || p.forward.is_some() {
            v.err(
                pp,
                "a web pane shows a page: no `command`, `agent`, `remote` or `forward`",
            );
        }
        validate_pane_common(v, cfg, s, p, pp);
        return;
    }
    if p.url.is_some() {
        v.err(
            format!("{pp}.url"),
            "`url` is for web panes (kind = \"web\")",
        );
    }
    if let Some(f) = &p.forward {
        validate_forward(v, cfg, s, p, pp, f);
    }
    match (&p.command, &p.agent) {
        (None, None) if p.forward.is_some() => {}
        (Some(_), Some(a)) if a.kind != AgentKind::Custom => v.err(
            pp,
            "set either `command` or `agent`, not both (or use agent.kind = \"custom\")",
        ),
        (None, Some(a)) if a.kind == AgentKind::Custom => {
            v.err(pp, "agent.kind = \"custom\" needs `command`")
        }
        (None, None) if p.kind != PaneKind::Console => {
            v.err(pp, "agent and server panes need `command` or `agent`")
        }
        _ => {}
    }
    if let Some(cmd) = &p.command {
        if cmd.is_empty() || cmd[0].trim().is_empty() {
            v.err(format!("{pp}.command"), "command is empty");
        }
    }
    if let Some(a) = &p.agent {
        if a.kind == AgentKind::OllamaClaude && a.model.as_deref().unwrap_or("").is_empty() {
            v.err(format!("{pp}.agent.model"), "ollama-claude needs a model");
        }
    }
    if let Some(r) = &p.remote {
        if let Some(m) = &r.machine {
            if cfg.machine(m).is_none() {
                v.err(format!("{pp}.remote.machine"), format!("no machine '{m}'"));
            }
        }
        if let Some(a) = &r.attach {
            if r.ssh.is_none() || a.is_empty() || a.chars().any(char::is_control) {
                v.err(
                    format!("{pp}.remote.attach"),
                    "the name of a tmux session on an ssh host",
                );
            }
        }
        if r.ssh.as_deref().is_some_and(|h| h.starts_with('-')) {
            v.err(
                format!("{pp}.remote.ssh"),
                "a host name can't start with '-'",
            );
        }
        if r.persist && r.ssh.is_none() {
            v.err(
                format!("{pp}.remote.persist"),
                "only for ssh: it keeps the program alive on the server with tmux",
            );
        }
        if let Some(c) = &r.docker {
            if r.ssh.is_some() || r.wsl.is_some() {
                v.err(
                    format!("{pp}.remote"),
                    "set one of `ssh`, `wsl` or `docker`, not several",
                );
            } else if c.trim().is_empty() || c.contains(char::is_whitespace) {
                v.err(format!("{pp}.remote.docker"), "a container name or id");
            } else if r.port.is_some() || r.identity.is_some() {
                v.err(format!("{pp}.remote"), "`port` and `identity` are for ssh");
            }
        } else {
            match (&r.ssh, &r.wsl) {
            (Some(_), Some(_)) => v.err(
                format!("{pp}.remote"),
                "set either `ssh` or `wsl`, not both",
            ),
            (None, None) => v.err(
                format!("{pp}.remote"),
                "set `ssh` (a host), `wsl` (a distribution, \"\" = default) or `docker` (a container)",
            ),
            (Some(h), None) if h.trim().is_empty() || h.contains(char::is_whitespace) => v.err(
                format!("{pp}.remote.ssh"),
                "a host name, like my-server or user@host",
            ),
            (None, Some(_)) if r.port.is_some() || r.identity.is_some() => {
                v.err(format!("{pp}.remote"), "`port` and `identity` are for ssh")
            }
            _ => {}
        }
        }
    }
    validate_pane_common(v, cfg, s, p, pp);
}

/// What every pane is checked for, browser panes too: its profile, secrets and startup.
fn validate_pane_common(v: &mut V, cfg: &Config, s: &Space, p: &Pane, pp: &str) {
    // "" is this PC's own login
    if let Some(pr) = p.profile.as_ref().filter(|pr| !pr.is_empty()) {
        if !cfg.profiles.contains_key(pr) {
            v.err(format!("{pp}.profile"), format!("no profile named '{pr}'"));
        }
    }
    for (k, val) in &p.env_from {
        if !val.starts_with("secret:") || val.len() <= "secret:".len() {
            v.err(
                format!("{pp}.env_from.{k}"),
                "value must be \"secret:<credential name>\"",
            );
        }
    }

    let st = &p.startup;
    let sp = format!("{pp}.startup");
    for (name, d) in [
        ("delay", &st.delay),
        ("timeout", &st.timeout),
        ("restart_delay", &st.restart_delay),
        ("restart_window", &st.restart_window),
        ("stop_timeout", &st.stop_timeout),
    ] {
        v.dur(format!("{sp}.{name}"), d);
    }
    if !(st.restart_backoff >= 1.0 && st.restart_backoff <= 10.0) {
        v.err(format!("{sp}.restart_backoff"), "must be between 1 and 10");
    }
    if let Some(pre) = &st.pre_start {
        if pre.is_empty() {
            v.err(format!("{sp}.pre_start"), "pre_start is empty");
        }
    }
    for n in &st.notify {
        if !["crash", "ready", "exit"].contains(&n.as_str()) {
            v.err(
                format!("{sp}.notify"),
                format!("'{n}' is not crash | ready | exit"),
            );
        }
    }
    if let Some(r) = &st.ready {
        let set = [
            r.port.is_some(),
            r.url.is_some(),
            r.output.is_some(),
            r.delay.is_some(),
        ]
        .iter()
        .filter(|b| **b)
        .count();
        if set != 1 {
            v.err(
                format!("{sp}.ready"),
                "set exactly one of port, url, output, delay",
            );
        }
        if r.status.is_some() && r.url.is_none() {
            v.err(format!("{sp}.ready.status"), "status only applies to url");
        }
        if let Some(d) = &r.delay {
            v.dur(format!("{sp}.ready.delay"), d);
        }
        // a pattern that isn't a valid regex would never match: the pane never counts as ready
        if let Some(o) = &r.output {
            if let Err(e) = regex::Regex::new(o) {
                v.err(
                    format!("{sp}.ready.output"),
                    format!(
                        "not a valid pattern: {}",
                        e.to_string().lines().last().unwrap_or("")
                    ),
                );
            }
        }
        if let Some(u) = &r.url {
            if !(u.starts_with("http://") || u.starts_with("https://")) {
                v.err(
                    format!("{sp}.ready.url"),
                    "must start with http:// or https://",
                );
            }
        }
    }
    for dep in &st.depends_on {
        match resolve_dep(cfg, &s.id, dep) {
            Some((ds, dp)) if ds == s.id && dp == p.id => {
                v.err(format!("{sp}.depends_on"), "a pane can't depend on itself")
            }
            Some(_) => {}
            None => v.err(
                format!("{sp}.depends_on"),
                format!("'{dep}' does not exist"),
            ),
        }
    }
}

/// "pane" (same space) or "space/pane" → (space, pane) if it exists.
pub fn resolve_dep(cfg: &Config, from_space: &str, dep: &str) -> Option<(String, String)> {
    let (sid, pid) = match dep.split_once('/') {
        Some((s, p)) => (s, p),
        None => (from_space, dep),
    };
    cfg.space(sid)?.pane(pid)?;
    Some((sid.to_string(), pid.to_string()))
}

fn find_cycle(cfg: &Config) -> Option<Vec<String>> {
    let mut graph: HashMap<String, Vec<String>> = HashMap::new();
    for s in &cfg.spaces {
        for p in &s.panes {
            let key = format!("{}/{}", s.id, p.id);
            let deps = p
                .startup
                .depends_on
                .iter()
                .filter_map(|d| resolve_dep(cfg, &s.id, d).map(|(a, b)| format!("{a}/{b}")))
                .collect();
            graph.insert(key, deps);
        }
    }
    // 0 = unvisited, 1 = on stack, 2 = done
    let mut state: HashMap<&str, u8> = HashMap::new();
    let mut stack: Vec<String> = Vec::new();
    fn dfs<'a>(
        n: &'a str,
        g: &'a HashMap<String, Vec<String>>,
        state: &mut HashMap<&'a str, u8>,
        stack: &mut Vec<String>,
    ) -> Option<Vec<String>> {
        state.insert(n, 1);
        stack.push(n.to_string());
        for m in g.get(n).into_iter().flatten() {
            match state.get(m.as_str()).copied().unwrap_or(0) {
                1 => {
                    let start = stack.iter().position(|x| x == m).unwrap_or(0);
                    let mut c = stack[start..].to_vec();
                    c.push(m.clone());
                    return Some(c);
                }
                0 => {
                    if let Some(c) = dfs(m, g, state, stack) {
                        return Some(c);
                    }
                }
                _ => {}
            }
        }
        stack.pop();
        state.insert(n, 2);
        None
    }
    let mut keys: Vec<&String> = graph.keys().collect();
    keys.sort();
    for k in keys {
        if state.get(k.as_str()).copied().unwrap_or(0) == 0 {
            if let Some(c) = dfs(k, &graph, &mut state, &mut stack) {
                return Some(c);
            }
        }
    }
    None
}

/// "08:00-20:00" → ((8,0),(20,0))
pub fn parse_hours(s: &str) -> Option<((u32, u32), (u32, u32))> {
    let (a, b) = s.split_once('-')?;
    let hm = |t: &str| -> Option<(u32, u32)> {
        let (h, m) = t.trim().split_once(':')?;
        let (h, m) = (h.parse().ok()?, m.parse().ok()?);
        (h < 24 && m < 60).then_some((h, m))
    };
    Some((hm(a)?, hm(b)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(toml_src: &str) -> Config {
        toml::from_str(toml_src).unwrap()
    }

    #[test]
    fn a_ready_pattern_must_be_a_valid_regex() {
        let bad = cfg(r#"
            [[spaces]]
            id = "a"
            [[spaces.panes]]
            id = "api"
            command = ["npm", "start"]
            startup = { ready = { output = "listening (on" } }
        "#);
        assert!(validate(&bad)
            .iter()
            .any(|p| p.path.ends_with(".ready.output")));
        let good = cfg(r#"
            [[spaces]]
            id = "a"
            [[spaces.panes]]
            id = "api"
            command = ["npm", "start"]
            startup = { ready = { output = "listening (on|at)" } }
        "#);
        assert!(validate(&good).is_empty(), "{:?}", validate(&good));
    }

    #[test]
    fn a_web_pane_gets_the_startup_checks_too() {
        let c = cfg(r#"
            [[spaces]]
            id = "a"
            [[spaces.panes]]
            id = "docs"
            kind = "web"
            url = "http://localhost:3000"
            startup = { depends_on = ["nope"], delay = "abc" }
        "#);
        let probs = validate(&c);
        assert!(probs.len() >= 2, "{probs:?}");
    }

    #[test]
    fn a_web_pane_needs_a_page_and_runs_nothing() {
        let ok = cfg(r#"
            [[spaces]]
            id = "a"
            [[spaces.panes]]
            id = "docs"
            kind = "web"
            url = "http://localhost:3000"
        "#);
        assert!(validate(&ok).is_empty(), "{:?}", validate(&ok));
        let no_url = cfg(r#"
            [[spaces]]
            id = "a"
            [[spaces.panes]]
            id = "docs"
            kind = "web"
        "#);
        assert!(validate(&no_url).iter().any(|p| p.path.ends_with(".url")));
        let with_cmd = cfg(r#"
            [[spaces]]
            id = "a"
            [[spaces.panes]]
            id = "docs"
            kind = "web"
            url = "https://a.b"
            command = ["npm", "start"]
        "#);
        assert!(!validate(&with_cmd).is_empty());
        let url_elsewhere = cfg(r#"
            [[spaces]]
            id = "a"
            [[spaces.panes]]
            id = "api"
            command = ["npm", "start"]
            url = "https://a.b"
        "#);
        assert!(validate(&url_elsewhere)
            .iter()
            .any(|p| p.path.ends_with(".url")));
    }

    #[test]
    fn minimal_is_valid() {
        assert!(validate(&Config::default()).is_empty());
        let c = cfg(r#"
            [[spaces]]
            id = "a"
            [[spaces.panes]]
            id = "shell"
        "#);
        assert!(validate(&c).is_empty(), "{:?}", validate(&c));
    }

    #[test]
    fn catches_problems() {
        let c = cfg(r##"
            [[spaces]]
            id = "Bad Id"
            color = "red"
            [[spaces.panes]]
            id = "api"
            kind = "server"
            [spaces.panes.startup]
            delay = "soon"
            depends_on = ["nope"]
            ready = { port = 1, url = "http://x" }
        "##);
        let msgs: Vec<String> = validate(&c).iter().map(|p| p.to_string()).collect();
        let all = msgs.join("\n");
        assert!(all.contains("id must be a slug"), "{all}");
        assert!(all.contains("not a color"), "{all}");
        assert!(all.contains("need `command` or `agent`"), "{all}");
        assert!(all.contains("not a duration"), "{all}");
        assert!(all.contains("'nope' does not exist"), "{all}");
        assert!(all.contains("exactly one"), "{all}");
    }

    #[test]
    fn detects_cycles() {
        let c = cfg(r#"
            [[spaces]]
            id = "s"
            [[spaces.panes]]
            id = "a"
            command = ["x"]
            startup = { depends_on = ["b"] }
            [[spaces.panes]]
            id = "b"
            command = ["x"]
            startup = { depends_on = ["a"] }
        "#);
        let all: Vec<String> = validate(&c).iter().map(|p| p.to_string()).collect();
        assert!(all.iter().any(|m| m.contains("cycle")), "{all:?}");
    }

    #[test]
    fn unknown_fields_rejected() {
        assert!(toml::from_str::<Config>("[[spaces]]\nid='a'\ncolour='#fff'").is_err());
    }
}
