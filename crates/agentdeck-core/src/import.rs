//! Import old launchers: `.bat`/`.cmd` (cd, set, title, one command) and `.ps1` files that
//! open Windows Terminal tabs from an argument array (`--title`, `--tabColor`, `-d`, command).
//! Best effort: the result is shown for review and only written with `--write`.

use crate::model::*;
use crate::util::{slugify, split_command};
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Default)]
pub struct Imported {
    pub spaces: Vec<Space>,
    pub notes: Vec<String>,
}

pub fn import_file(path: &Path) -> Result<Imported> {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let path = abs.as_path();
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("imported");
    let dir = path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("ps1") => Ok(import_ps1(&text, stem)),
        Some("bat") | Some("cmd") => import_bat(&text, stem, &dir),
        _ => anyhow::bail!(
            "{} is not a .bat, .cmd or .ps1 file: only those can be imported",
            path.display()
        ),
    }
}

// ---------------------------------------------------------------- .bat

pub fn import_bat(text: &str, stem: &str, dir: &str) -> Result<Imported> {
    let mut out = Imported::default();
    let dp0 = if dir.is_empty() {
        String::new()
    } else {
        format!("{}\\", dir.trim_end_matches('\\'))
    };
    let mut vars: BTreeMap<String, String> = BTreeMap::new();
    let mut title: Option<String> = None;
    let mut cwd: Option<String> = None;
    let mut command: Option<String> = None;
    let mut others: Vec<String> = Vec::new();

    // (`cd x && claude` is two commands)
    let commands = text
        .lines()
        .map(|l| l.trim().trim_start_matches('@').trim())
        .filter(|l| !l.starts_with(':'))
        .flat_map(|l| {
            let word = l.split_whitespace().next().unwrap_or("");
            // the rest of these lines is their own business
            if ["rem", "echo", "if", "for"]
                .iter()
                .any(|w| word.eq_ignore_ascii_case(w))
            {
                vec![l]
            } else {
                chain(l)
            }
        });
    for line in commands {
        let line = line.trim().trim_start_matches('@').trim();
        let line = match line.get(..5) {
            Some(w) if w.eq_ignore_ascii_case("call ") => line[5..].trim(),
            _ => line,
        };
        let lower = line.to_ascii_lowercase();
        if line.is_empty() {
            continue;
        }
        let first = lower.split_whitespace().next().unwrap_or("");
        match first {
            "rem" | "echo" | "setlocal" | "endlocal" | "pause" | "goto" | "exit" | "if"
            | "chcp" | "cls" | "for" => continue,
            "title" => title = Some(line[5..].trim().to_string()),
            "cd" | "pushd" | "chdir" => {
                let rest = line[first.len()..].trim();
                let rest = rest
                    .strip_prefix("/d")
                    .or_else(|| rest.strip_prefix("/D"))
                    .unwrap_or(rest)
                    .trim();
                cwd = Some(unquote(&subst(rest, &vars, &dp0)));
            }
            "set" => {
                let rest = line[3..].trim();
                if rest.starts_with('/') {
                    continue;
                }
                let rest = unquote(rest);
                if let Some((k, v)) = rest.split_once('=') {
                    vars.insert(k.trim().to_string(), subst(v, &vars, &dp0));
                }
            }
            _ => {
                if command.is_none() {
                    command = Some(line.to_string());
                } else {
                    others.push(line.to_string());
                }
            }
        }
    }

    let Some(cmd_line) = command else {
        out.notes.push(format!("{stem}: no command found"));
        return Ok(out);
    };

    if !others.is_empty() {
        out.notes.push(format!(
            "{stem}: only the first command was imported ({cmd_line}); left out: {}",
            others.join(" ; ")
        ));
    }

    // `powershell ... -File x.ps1` → import that script instead.
    let argv_raw = split_command(&cmd_line);
    if let Some(i) = argv_raw
        .iter()
        .position(|a| a.eq_ignore_ascii_case("-file"))
    {
        if let Some(f) = argv_raw.get(i + 1) {
            let script = subst(f, &vars, &dp0);
            out.notes
                .push(format!("{stem}: runs {script}; importing that script"));
            match std::fs::read_to_string(&script) {
                Ok(t) => {
                    let mut sub = import_ps1(&t, stem);
                    out.notes.append(&mut sub.notes);
                    out.spaces.append(&mut sub.spaces);
                }
                Err(e) => out
                    .notes
                    .push(format!("{stem}: could not read {script}: {e}")),
            }
            return Ok(out);
        }
    }

    // Variables used inside the command are locals (substituted); the rest are env for the program.
    let used: Vec<String> = vars
        .keys()
        .filter(|k| cmd_line.contains(&format!("%{k}%")))
        .cloned()
        .collect();
    let mut argv: Vec<String> = split_command(&subst(&cmd_line, &vars, &dp0));
    // the console shows the output: `> log.txt` would only reach the program as words
    if let Some(at) = argv.iter().position(|a| is_redirect(a)) {
        argv.truncate(at);
        out.notes
            .push(format!("{stem}: the output redirection was left out"));
    }
    let env: BTreeMap<String, String> = vars
        .into_iter()
        .filter(|(k, _)| !used.contains(k))
        .collect();

    let name = title.clone().unwrap_or_else(|| stem.to_string());
    let mut pane = pane_from_argv(&argv, &name);
    pane.id = short_id(&pane);
    pane.env = env;
    pane.cwd = None;
    let space = Space {
        id: slugify(stem),
        name: Some(name),
        folder: cwd,
        panes: vec![pane],
        ..Default::default()
    };
    out.spaces.push(space);
    Ok(out)
}

/// The commands of a line joined by `&` / `&&` (outside quotes). What follows `||` (only on
/// failure) or `|` (a pipe) is not one of them.
fn chain(s: &str) -> Vec<&str> {
    let (mut in_q, mut from, mut out) = (false, 0, Vec::new());
    let b = s.as_bytes();
    for i in 0..b.len() {
        match b[i] {
            b'"' => in_q = !in_q,
            // (`2>&1` and `^&` are not joints)
            b'&' if !in_q && !matches!(i.checked_sub(1).map(|j| b[j]), Some(b'>' | b'^')) => {
                out.push(&s[from..i]);
                from = i + 1;
            }
            b'|' if !in_q => {
                out.push(&s[from..i]);
                return out;
            }
            _ => {}
        }
    }
    out.push(&s[from..]);
    out
}

/// `>`, `>>log`, `2>&1`…
fn is_redirect(a: &str) -> bool {
    a.trim_start_matches(|c: char| c.is_ascii_digit())
        .starts_with('>')
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    t.strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(t)
        .to_string()
}

/// %~dp0 and variables set earlier in the file. Others (%LOCALAPPDATA%…) stay for launch time.
fn subst(s: &str, vars: &BTreeMap<String, String>, dp0: &str) -> String {
    let mut r = s.replace("%~dp0", dp0);
    for (k, v) in vars {
        r = r.replace(&format!("%{k}%"), v);
    }
    r
}

// ---------------------------------------------------------------- .ps1

pub fn import_ps1(text: &str, stem: &str) -> Imported {
    let mut out = Imported::default();
    let mut vars: BTreeMap<String, String> = BTreeMap::new();
    for line in text.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix('$') {
            if let Some((name, val)) = rest.split_once('=') {
                let toks = ps_tokens(val.trim());
                if let [Tok::Str(s)] = toks.as_slice() {
                    vars.insert(name.trim().to_ascii_lowercase(), s.clone());
                }
            }
        }
    }
    let Some(start) = text.find("@(") else {
        out.notes
            .push(format!("{stem}: no argument array @( … ) found"));
        return out;
    };
    let body = &text[start + 2..];
    let end = find_close(body).unwrap_or(body.len());
    let toks: Vec<String> = ps_tokens(&body[..end])
        .into_iter()
        .map(|t| match t {
            Tok::Str(s) => s,
            Tok::Var(v) => vars
                .get(&v.to_ascii_lowercase())
                .cloned()
                .unwrap_or(format!("${v}")),
        })
        .collect();

    let mut space = Space {
        id: slugify(stem),
        name: Some(stem.to_string()),
        ..Default::default()
    };
    for seg in toks.split(|t| t == ";") {
        let mut title = None;
        let mut color = None;
        let mut dir = None;
        let mut i = 0;
        let mut rest: Vec<String> = Vec::new();
        while i < seg.len() {
            match seg[i].as_str() {
                "-w" | "--window" => i += 2,
                "new-tab" | "nt" => i += 1,
                "--title" => {
                    title = seg.get(i + 1).cloned();
                    i += 2
                }
                "--tabColor" => {
                    color = seg.get(i + 1).cloned();
                    i += 2
                }
                "-d" | "--startingDirectory" => {
                    dir = seg.get(i + 1).cloned();
                    i += 2
                }
                "-p" | "--profile" => i += 2,
                _ => {
                    rest = seg[i..].to_vec();
                    break;
                }
            }
        }
        if rest.is_empty() {
            continue;
        }
        let argv = unwrap_shell(&rest);
        let name = title
            .clone()
            .unwrap_or_else(|| argv.first().cloned().unwrap_or_default());
        let mut pane = pane_from_argv(&argv, &name);
        let mut id = slugify(&name);
        let mut n = 2;
        while space.panes.iter().any(|p| p.id == id) {
            id = format!("{}-{n}", slugify(&name));
            n += 1;
        }
        pane.id = id;
        pane.name = title;
        pane.color = color.filter(|c| crate::util::is_color(c));
        pane.cwd = dir;
        space.panes.push(pane);
    }
    if space.panes.is_empty() {
        out.notes.push(format!("{stem}: no tabs found"));
    } else {
        out.spaces.push(space);
    }
    out
}

/// `powershell -NoExit -Command "x y"` / `cmd /k x` → argv of x.
fn unwrap_shell(argv: &[String]) -> Vec<String> {
    let prog = argv[0].to_ascii_lowercase();
    let prog = prog.trim_end_matches(".exe");
    if prog.ends_with("powershell") || prog.ends_with("pwsh") {
        if let Some(i) = argv
            .iter()
            .position(|a| a.eq_ignore_ascii_case("-command") || a.eq_ignore_ascii_case("-c"))
        {
            return split_command(&argv[i + 1..].join(" "));
        }
    }
    if prog.ends_with("cmd") {
        if let Some(i) = argv
            .iter()
            .position(|a| a.eq_ignore_ascii_case("/k") || a.eq_ignore_ascii_case("/c"))
        {
            return argv[i + 1..].to_vec();
        }
    }
    argv.to_vec()
}

#[derive(Debug, PartialEq)]
enum Tok {
    Str(String),
    Var(String),
}

/// Strings ('…', "…") and $variables, skipping commas, comments and newlines.
fn ps_tokens(s: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '#' => {
                while i < c.len() && c[i] != '\n' {
                    i += 1
                }
            }
            q @ ('"' | '\'') => {
                let mut v = String::new();
                i += 1;
                while i < c.len() {
                    if c[i] == q {
                        if c.get(i + 1) == Some(&q) {
                            v.push(q);
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    if q == '"' && c[i] == '`' && i + 1 < c.len() {
                        v.push(c[i + 1]);
                        i += 2;
                        continue;
                    }
                    v.push(c[i]);
                    i += 1;
                }
                out.push(Tok::Str(v));
                i += 1;
            }
            '$' => {
                let mut v = String::new();
                i += 1;
                while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                    v.push(c[i]);
                    i += 1;
                }
                out.push(Tok::Var(v));
            }
            _ => i += 1,
        }
    }
    out
}

/// Index of the `)` that closes an `@(` (skipping strings and comments).
fn find_close(s: &str) -> Option<usize> {
    let mut depth = 1;
    let mut quote: Option<char> = None;
    let mut comment = false;
    for (i, ch) in s.char_indices() {
        if comment {
            if ch == '\n' {
                comment = false;
            }
            continue;
        }
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '#' => comment = true,
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            },
        }
    }
    None
}

// ---------------------------------------------------------------- argv → pane

fn base_name(p: &str) -> String {
    let b = p
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(p)
        .to_ascii_lowercase();
    b.trim_end_matches(".exe")
        .trim_end_matches(".cmd")
        .to_string()
}

pub fn pane_from_argv(argv: &[String], name: &str) -> Pane {
    let mut pane = Pane {
        id: slugify(name),
        ..Default::default()
    };
    if argv.is_empty() {
        return pane;
    }
    let prog = base_name(&argv[0]);
    let program = (argv[0].contains('\\') || argv[0].contains('/')).then(|| argv[0].clone());
    let args = &argv[1..];
    let agent = match prog.as_str() {
        "claude" => {
            let mut a = Agent {
                kind: AgentKind::Claude,
                program,
                ..Default::default()
            };
            take_claude_flags(args, &mut a);
            Some(a)
        }
        "codex" => {
            let mut a = Agent {
                kind: AgentKind::Codex,
                program,
                ..Default::default()
            };
            let mut i = 0;
            while i < args.len() {
                if args[i] == "resume" && i + 1 < args.len() {
                    a.resume = Some(args[i + 1].clone());
                    i += 2;
                } else if (args[i] == "--model" || args[i] == "-m") && i + 1 < args.len() {
                    a.model = Some(args[i + 1].clone());
                    i += 2;
                } else {
                    a.flags.push(args[i].clone());
                    i += 1;
                }
            }
            Some(a)
        }
        "ollama"
            if args.first().map(|s| s.as_str()) == Some("launch")
                && args.get(1).map(|s| s.as_str()) == Some("claude") =>
        {
            let mut a = Agent {
                kind: AgentKind::OllamaClaude,
                program,
                ..Default::default()
            };
            let after = &args[2..];
            let split = after.iter().position(|x| x == "--").unwrap_or(after.len());
            let mut i = 0;
            while i < split {
                if after[i] == "--model" && i + 1 < split {
                    a.model = Some(after[i + 1].clone());
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if split < after.len() {
                take_claude_flags(&after[split + 1..], &mut a);
            }
            Some(a)
        }
        _ => None,
    };
    match agent {
        Some(a) => {
            pane.kind = PaneKind::Agent;
            pane.agent = Some(a);
        }
        None => {
            let joined = argv.join(" ").to_ascii_lowercase();
            let serverish = [
                "npm", "pnpm", "yarn", "bun", "node", "deno", "vite", "next", "uvicorn", "rails",
                "dotnet",
            ]
            .contains(&prog.as_str())
                || joined.contains(" start")
                || joined.contains(" dev")
                || joined.contains(" serve");
            pane.kind = if serverish {
                PaneKind::Server
            } else {
                PaneKind::Console
            };
            pane.command = Some(argv.to_vec());
        }
    }
    pane
}

/// A short pane id: the agent kind or the program name ("claude", "codex", "npm").
fn short_id(p: &Pane) -> String {
    match &p.agent {
        Some(a) => match a.kind {
            AgentKind::Claude => "claude".into(),
            AgentKind::Codex => "codex".into(),
            AgentKind::OllamaClaude => "local-claude".into(),
            AgentKind::Custom => "agent".into(),
        },
        None => p
            .command
            .as_ref()
            .and_then(|c| c.first())
            .map(|c| slugify(&base_name(c)))
            .unwrap_or_else(|| "shell".into()),
    }
}

fn take_claude_flags(args: &[String], a: &mut Agent) {
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--resume" | "-r" if i + 1 < args.len() => {
                a.resume = Some(args[i + 1].clone());
                i += 2;
            }
            "--model" if i + 1 < args.len() && a.kind == AgentKind::Claude => {
                a.model = Some(args[i + 1].clone());
                i += 2;
            }
            _ => {
                a.flags.push(args[i].clone());
                i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launcher_written_on_one_line() {
        let r = import_bat(
            "@echo off\r\nset A=1\r\ncd /d \"C:\\code\\shop app\" && claude --model opus || pause\r\n",
            "one",
            "",
        )
        .unwrap();
        let s = &r.spaces[0];
        assert_eq!(s.folder.as_deref(), Some("C:\\code\\shop app"));
        assert_eq!(
            s.panes[0].agent.as_ref().unwrap().model.as_deref(),
            Some("opus")
        );
        assert_eq!(s.panes[0].env["A"], "1");
    }

    #[test]
    fn call_redirections_and_later_commands() {
        let r = import_bat("call npm run dev > log.txt 2>&1\r\nnpm test\r\n", "two", "").unwrap();
        let cmd = r.spaces[0].panes[0].command.clone().unwrap();
        assert_eq!(cmd, ["npm", "run", "dev"]);
        assert!(
            r.notes.iter().any(|n| n.contains("npm test")),
            "{:?}",
            r.notes
        );
    }

    #[test]
    fn bat_with_ollama_and_env() {
        let bat = r#"@echo off
title My local agent
cd /d "C:\Work"
set CLAUDE_CODE_AUTO_COMPACT_WINDOW=262144
set "OLLAMA=%LOCALAPPDATA%\Programs\Ollama\ollama.exe"
if not exist "%OLLAMA%" set "OLLAMA=ollama"
rem comment
"%OLLAMA%" launch claude --model m:4bit -- --bare --resume abc-123
if errorlevel 1 pause
"#;
        let r = import_bat(bat, "local", "C:\\Desktop").unwrap();
        let s = &r.spaces[0];
        assert_eq!(s.id, "local");
        assert_eq!(s.panes[0].id, "local-claude");
        assert_eq!(s.folder.as_deref(), Some("C:\\Work"));
        let p = &s.panes[0];
        let a = p.agent.as_ref().unwrap();
        assert_eq!(a.kind, AgentKind::OllamaClaude);
        assert_eq!(a.model.as_deref(), Some("m:4bit"));
        assert_eq!(a.resume.as_deref(), Some("abc-123"));
        assert_eq!(a.flags, vec!["--bare"]);
        assert_eq!(
            a.program.as_deref(),
            Some("%LOCALAPPDATA%\\Programs\\Ollama\\ollama.exe")
        );
        assert_eq!(
            p.env
                .get("CLAUDE_CODE_AUTO_COMPACT_WINDOW")
                .map(|s| s.as_str()),
            Some("262144")
        );
        assert!(!p.env.contains_key("OLLAMA"));
    }

    #[test]
    fn bat_codex_with_dp0() {
        let bat = "@echo off\nsetlocal\ntitle Codex\ncd /d \"%~dp0\" || goto failed\n\"codex.exe\" resume 0000-1111\nif errorlevel 1 goto failed\n:failed\npause\n";
        let r = import_bat(bat, "Open Codex", "C:\\Desk").unwrap();
        let s = &r.spaces[0];
        assert_eq!(s.id, "open-codex");
        assert_eq!(s.folder.as_deref(), Some("C:\\Desk\\"));
        let a = s.panes[0].agent.as_ref().unwrap();
        assert_eq!(a.kind, AgentKind::Codex);
        assert_eq!(a.resume.as_deref(), Some("0000-1111"));
    }

    #[test]
    fn ps1_wt_tabs() {
        let ps = r##"
$Dir1 = "C:\code\api"
$Cmd1 = "npm start"
$Cmd2 = 'claude --resume "s-1"'
# comment (with parens)
$wtArgs = @(
    "-w", "new",
    "--title", "api", "--tabColor", "#1565C0", "-d", $Dir1,
    "powershell", "-NoExit", "-Command", $Cmd1,
    ";",
    "new-tab", "--title", "agent", "--tabColor", "#00FFFF", "-d", $Dir1,
    "powershell", "-NoExit", "-Command", $Cmd2
)
& wt @wtArgs
"##;
        let r = import_ps1(ps, "Stuff");
        let s = &r.spaces[0];
        assert_eq!(s.panes.len(), 2);
        assert_eq!(s.panes[0].kind, PaneKind::Server);
        assert_eq!(
            s.panes[0].command.as_ref().unwrap(),
            &vec!["npm".to_string(), "start".into()]
        );
        assert_eq!(s.panes[0].color.as_deref(), Some("#1565C0"));
        assert_eq!(s.panes[0].cwd.as_deref(), Some("C:\\code\\api"));
        assert_eq!(
            s.panes[1].agent.as_ref().unwrap().resume.as_deref(),
            Some("s-1")
        );
    }
}
