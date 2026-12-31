//! Sharing spaces: a space as a file with nothing personal in it (to give to someone, keep as a
//! template, or take to another PC), templates to start a space from, and putting such a file
//! into a config.
//!
//! A shared space is an ordinary AgentDeck config with one space in it, so a file exported here
//! can also be dropped on the window. What is left out: secrets (`env_from`, and variables whose
//! name says they are one), Claude / Codex session ids, the git identity and SSH key, the task
//! (worktree) link, and your home folder (written as `~`). Profiles are kept as empty names to fill
//! in on the other side, since their values are paths and logins of this PC.

use crate::model::*;
use crate::store;
use crate::util::slugify;
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::path::Path;

// ---------------------------------------------------------------- export

/// A shareable file, and what was taken out of it (to tell the person).
pub struct Shared {
    pub text: String,
    pub notes: Vec<String>,
}

/// Variable names that hold something that should not be shared.
fn looks_secret(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    [
        "KEY",
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "AUTH",
        "PAT",
    ]
    .iter()
    .any(|w| {
        n.split(|c: char| !c.is_ascii_alphanumeric()).any(|part| {
            part == *w || (part.len() > w.len() && part.ends_with(w) && *w != "PAT" && *w != "AUTH")
        })
    })
}

/// Export space `id` of `cfg` as a shareable file. `home` is this PC's user folder (written as `~`).
pub fn export_space(cfg: &Config, id: &str, home: &str) -> Result<Shared> {
    let mut space = cfg
        .space(id)
        .with_context(|| format!("no space '{id}'"))?
        .clone();
    let mut notes = Vec::new();
    if space.task.take().is_some() {
        notes.push("left out the link to its git worktree (task)".into());
    }
    if space.git_identity.take().is_some() {
        notes.push("left out the git identity (name, email, SSH key, GitHub login folder)".into());
    }
    let mut removed_refs = 0;
    for p in &mut space.panes {
        if !p.env_from.is_empty() {
            removed_refs += p.env_from.len();
            p.env_from.clear();
        }
        let secret: Vec<String> = p.env.keys().filter(|k| looks_secret(k)).cloned().collect();
        for k in secret {
            p.env.remove(&k);
            notes.push(format!(
                "pane {}: left out the variable {k} (it looks like a secret)",
                p.id
            ));
        }
        if let Some(a) = &mut p.agent {
            if a.resume.take().is_some() {
                notes.push(format!("pane {}: left out the session it resumes", p.id));
            }
        }
        if let Some(r) = &mut p.remote {
            // the saved machine stays on this PC: the address travels with the pane
            r.machine = None;
            if r.identity.take().is_some() {
                notes.push(format!("pane {}: left out the SSH key file", p.id));
            }
        }
    }
    if removed_refs > 0 {
        notes.push(format!("left out {removed_refs} secret reference(s) (env_from): set them again after importing"));
    }
    // profiles stay as names, with their values left for the other side
    let mut profiles = BTreeMap::new();
    let used: Vec<String> = std::iter::once(space.profile.clone())
        .chain(space.panes.iter().map(|p| p.profile.clone()))
        .flatten()
        .collect();
    for name in &used {
        if let Some(vars) = cfg.profiles.get(name) {
            let keys: Vec<&str> = vars.keys().map(String::as_str).collect();
            notes.push(format!(
                "profile \"{name}\" is empty in the file (it set {}): fill it in on the other PC",
                keys.join(", ")
            ));
        }
        profiles.insert(name.clone(), BTreeMap::new());
    }
    let one = Config {
        machines: Vec::new(),
        version: 1,
        settings: Settings::default(),
        profiles,
        git_logins: Default::default(),
        spaces: vec![space],
    };
    // a file with just the space (and the names of its profiles), not this PC's settings
    let mut table = toml::Table::try_from(&one)?;
    table.remove("settings");
    let body = toml::to_string_pretty(&table)?;
    let mut text = format!(
        "# An AgentDeck space, shared as a file. Drop it on the AgentDeck window, or run\n\
         # `agentdeck space import <this file>`. Nothing personal is in it: look at the folder and\n\
         # the profiles before you use it.\n\n{body}"
    );
    let (t, replaced) = replace_home(&text, home);
    text = t;
    if replaced {
        notes.push("wrote your user folder as ~".into());
    }
    // what is shared must be something that imports
    store::parse_and_validate(&text).context("the exported space does not validate")?;
    Ok(Shared { text, notes })
}

/// Replace the user folder (in any of the ways it can be written in a TOML file) with `~`.
fn replace_home(text: &str, home: &str) -> (String, bool) {
    let home = home.trim_end_matches(['\\', '/']);
    if home.is_empty() {
        return (text.to_string(), false);
    }
    let variants = [
        home.to_string(),
        home.replace('\\', "/"),
        home.replace('/', "\\"),
        home.replace('/', "\\").replace('\\', "\\\\"),
    ];
    let mut out = text.to_string();
    let mut any = false;
    for v in variants.iter().filter(|v| !v.is_empty()) {
        let (t, hit) = replace_ci(&out, v);
        out = t;
        any |= hit;
    }
    (out, any)
}

/// Case-insensitive replace of `what` by `~`, only where it ends a path part (not `C:\Users\ada2`).
fn replace_ci(text: &str, what: &str) -> (String, bool) {
    let lower = text.to_lowercase();
    let w = what.to_lowercase();
    if lower.len() != text.len() {
        return (text.to_string(), false); // odd characters: leave it alone
    }
    let mut out = String::new();
    let (mut at, mut hit) = (0, false);
    while let Some(i) = lower[at..].find(&w) {
        let i = at + i;
        let end = i + w.len();
        let next = text[end..].chars().next();
        let ends_part =
            next.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '.'));
        out.push_str(&text[at..i]);
        if ends_part {
            out.push('~');
            hit = true;
        } else {
            out.push_str(&text[i..end]);
        }
        at = end;
    }
    out.push_str(&text[at..]);
    (out, hit)
}

// ---------------------------------------------------------------- templates

/// A space to start from: built in, or a shared space file kept in the templates folder.
#[derive(Clone, Debug)]
pub struct Template {
    /// What you type: "node".
    pub id: String,
    pub name: String,
    pub description: String,
    /// The file text (a config with one space).
    pub text: String,
    pub builtin: bool,
}

fn header_field(text: &str, field: &str) -> String {
    let prefix = format!("# {field}:");
    text.lines()
        .take_while(|l| l.starts_with('#') || l.trim().is_empty())
        .find_map(|l| l.strip_prefix(&prefix))
        .map(|v| v.trim().to_string())
        .unwrap_or_default()
}

fn template_from(id: &str, text: &str, builtin: bool) -> Template {
    let name = header_field(text, "name");
    Template {
        id: id.to_string(),
        name: if name.is_empty() {
            id.to_string()
        } else {
            name
        },
        description: header_field(text, "description"),
        text: text.to_string(),
        builtin,
    }
}

/// The templates that come with AgentDeck.
pub fn builtin_templates() -> Vec<Template> {
    [
        ("node", include_str!("templates/node.toml")),
        ("python", include_str!("templates/python.toml")),
        ("rust", include_str!("templates/rust.toml")),
        ("agents", include_str!("templates/agents.toml")),
    ]
    .iter()
    .map(|(id, text)| template_from(id, text, true))
    .collect()
}

/// Where a person's own templates are kept.
pub fn templates_dir(home_dir: &Path) -> std::path::PathBuf {
    home_dir.join("templates")
}

/// Every template: the built-in ones, then those in the templates folder (one with the same id as
/// a built-in one replaces it).
pub fn all_templates(home_dir: &Path) -> Vec<Template> {
    let mut v = builtin_templates();
    let Ok(rd) = std::fs::read_dir(templates_dir(home_dir)) else {
        return v;
    };
    let mut mine: Vec<Template> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("toml"))
        .filter_map(|e| {
            let id = e.path().file_stem()?.to_string_lossy().to_string();
            let text = std::fs::read_to_string(e.path()).ok()?;
            // only those that are a space file
            store::parse_and_validate(&text).ok()?;
            Some(template_from(&id, &text, false))
        })
        .collect();
    mine.sort_by(|a, b| a.id.cmp(&b.id));
    v.retain(|t| !mine.iter().any(|m| m.id == t.id));
    v.extend(mine);
    v
}

/// The template called `wanted`: by its id, or by the name it was saved under.
pub fn find_template<'a>(all: &'a [Template], wanted: &str) -> Option<&'a Template> {
    let by_id = |id: &str| all.iter().find(|t| t.id.eq_ignore_ascii_case(id));
    by_id(wanted)
        .or_else(|| all.iter().find(|t| t.name.eq_ignore_ascii_case(wanted)))
        .or_else(|| by_id(&slugify(wanted)))
}

/// Save a shareable text as a template of that name. Returns the id it was saved under.
pub fn save_template(home_dir: &Path, name: &str, text: &str) -> Result<String> {
    let id = slugify(name);
    if id.is_empty() {
        bail!("give the template a name");
    }
    let dir = templates_dir(home_dir);
    std::fs::create_dir_all(&dir)?;
    // the name is shown in the list
    let named = format!("# name: {}\n{text}", name.trim());
    std::fs::write(dir.join(format!("{id}.toml")), named)
        .with_context(|| format!("saving the template '{id}'"))?;
    Ok(id)
}

/// Remove a template of the templates folder (the built-in ones cannot be removed).
pub fn remove_template(home_dir: &Path, id: &str) -> Result<()> {
    let id = slugify(id);
    let f = templates_dir(home_dir).join(format!("{id}.toml"));
    if !f.is_file() {
        bail!("no template of your own called '{id}' (the built-in ones cannot be removed)");
    }
    std::fs::remove_file(f)?;
    Ok(())
}

/// A new space from a template. `id` must not be taken; `folder` is the project folder.
pub fn space_from_template(
    cfg: &Config,
    t: &Template,
    id: &str,
    name: Option<&str>,
    folder: Option<&str>,
) -> Result<(Space, Vec<String>)> {
    if cfg.space(id).is_some() {
        bail!("space '{id}' already exists");
    }
    let parsed = store::parse_and_validate(&t.text)
        .with_context(|| format!("template '{}' is not a valid space file", t.id))?;
    let mut s = parsed
        .spaces
        .into_iter()
        .next()
        .with_context(|| format!("template '{}' has no space", t.id))?;
    let mut notes = Vec::new();
    s.id = id.to_string();
    s.name = name.map(str::to_string).or(s.name);
    if let Some(f) = folder.filter(|f| !f.trim().is_empty()) {
        s.folder = Some(f.to_string());
    }
    s.task = None;
    // a profile the template names that this config does not have
    for pr in std::iter::once(&mut s.profile).chain(s.panes.iter_mut().map(|p| &mut p.profile)) {
        if let Some(n) = pr.clone() {
            if !cfg.profiles.contains_key(&n) {
                notes.push(format!(
                    "the template used the profile \"{n}\", which you do not have: left it out"
                ));
                *pr = None;
            }
        }
    }
    Ok((s, notes))
}

// ---------------------------------------------------------------- import

/// How a shared space is put in.
#[derive(Default)]
pub struct ImportOpts<'a> {
    /// A new id for the (first) space.
    pub id: Option<&'a str>,
    /// The project folder of the spaces.
    pub folder: Option<&'a str>,
}

pub struct Imported {
    /// The ids the spaces got.
    pub ids: Vec<String>,
    pub notes: Vec<String>,
}

/// Put the spaces of a shared file into `cfg`: ids already taken get -2, -3…; a profile `cfg`
/// does not have is added empty (to fill in); one it has is left as it is.
pub fn import_spaces(cfg: &mut Config, text: &str, opts: &ImportOpts) -> Result<Imported> {
    let other =
        store::parse_and_validate(text).context("that is not a valid AgentDeck space file")?;
    if other.spaces.is_empty() {
        bail!("the file has no space in it");
    }
    let mut ids = Vec::new();
    let mut notes = Vec::new();
    for (i, mut s) in other.spaces.into_iter().enumerate() {
        s.task = None;
        if i == 0 {
            if let Some(id) = opts.id {
                s.id = id.to_string();
            }
        }
        if let Some(f) = opts.folder.filter(|f| !f.trim().is_empty()) {
            s.folder = Some(f.to_string());
        }
        let base = if s.id.is_empty() {
            "space".to_string()
        } else {
            s.id.clone()
        };
        s.id = base.clone();
        let mut n = 2;
        while cfg.space(&s.id).is_some() {
            s.id = format!("{base}-{n}");
            n += 1;
        }
        ids.push(s.id.clone());
        cfg.spaces.push(s);
    }
    for (name, vars) in other.profiles {
        if let std::collections::btree_map::Entry::Vacant(e) = cfg.profiles.entry(name.clone()) {
            e.insert(vars);
            notes.push(format!("added the empty profile \"{name}\": give it its variables (agentdeck profile set {name} KEY=value)"));
        }
    }
    Ok(Imported { ids, notes })
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        store::parse_and_validate(
            r##"
            [profiles.work]
            CLAUDE_CONFIG_DIR = 'C:\Users\ada\.claude-work'

            [[spaces]]
            id = "api"
            name = "My API"
            folder = 'C:\Users\ada\code\api'
            profile = "work"
            git_identity = { name = "Ada", email = "ada@work.example", ssh_key = 'C:\Users\ada\.ssh\id_work' }

            [[spaces.panes]]
            id = "dev"
            kind = "server"
            command = ["npm", "run", "dev"]
            cwd = 'C:\Users\ada\code\api\web'
            env = { API_TOKEN = "hunter2", PORT = "3000", LOG_FILE = 'C:\Users\ada\logs\x.log' }
            env_from = { DB_PASSWORD = "secret:db" }

            [[spaces.panes]]
            id = "claude"
            kind = "agent"
            agent = { kind = "claude", resume = "0b9f6c0e-1111-2222-3333-444455556666" }

            [[spaces.panes]]
            id = "box"
            kind = "console"
            remote = { ssh = "dev@box.example", identity = 'C:\Users\ada\.ssh\id_box' }
        "##,
        )
        .unwrap()
    }

    #[test]
    fn an_exported_space_has_nothing_personal_in_it_and_imports_again() {
        let s = export_space(&cfg(), "api", r"C:\Users\ada").unwrap();
        for secret in [
            "hunter2",
            "ada@work.example",
            "id_work",
            "id_box",
            "0b9f6c0e",
            "DB_PASSWORD",
            "ada",
            "secret:db",
        ] {
            assert!(
                !s.text.contains(secret),
                "{secret} is in the file:\n{}",
                s.text
            );
        }
        // what is harmless stays, the home folder is written as ~
        assert!(s.text.contains("PORT"), "{}", s.text);
        assert!(s.text.contains(r"~\code\api"), "{}", s.text);
        assert!(s.text.contains(r"~\logs\x.log"), "{}", s.text);
        assert!(s.text.contains("dev@box.example"), "the host stays");
        // no settings of this PC
        assert!(
            !s.text.contains("[settings]") && !s.text.contains("default_shell"),
            "{}",
            s.text
        );
        // the profile stays as a name, empty
        assert!(
            s.text.contains("[profiles.work]") && !s.text.contains(".claude-work"),
            "{}",
            s.text
        );
        // and what was left out is said
        let notes = s.notes.join("\n");
        for want in [
            "API_TOKEN",
            "git identity",
            "session",
            "SSH key",
            "secret reference",
            "~",
            "profile \"work\"",
        ] {
            assert!(notes.contains(want), "{want} not in:\n{notes}");
        }
        // it imports into another config
        let mut other = Config::default();
        let r = import_spaces(&mut other, &s.text, &ImportOpts::default()).unwrap();
        assert_eq!(r.ids, vec!["api"]);
        assert!(other.profiles.contains_key("work") && other.profiles["work"].is_empty());
        assert_eq!(other.spaces[0].panes.len(), 3);
        assert!(r.notes.iter().any(|n| n.contains("empty profile")));
    }

    #[test]
    fn the_home_folder_is_found_however_it_is_written_but_not_in_a_longer_name() {
        let (t, hit) = replace_home(
            r#"a = 'C:\Users\ada\x'  b = "C:\\Users\\ada\\y"  c = 'c:/users/Ada/z'  d = 'C:\Users\ada2\w'"#,
            r"C:\Users\ada",
        );
        assert!(hit);
        assert!(
            t.contains(r"'~\x'") && t.contains(r#""~\\y""#) && t.contains("'~/z'"),
            "{t}"
        );
        assert!(
            t.contains(r"C:\Users\ada2\w"),
            "a longer name is left alone: {t}"
        );
        assert!(!replace_home("nothing here", r"C:\Users\ada").1);
        assert!(!replace_home("x", "").1);
    }

    #[test]
    fn what_looks_like_a_secret_is_found() {
        for s in [
            "API_TOKEN",
            "GITHUB_TOKEN",
            "SECRET",
            "db_password",
            "OPENAI_API_KEY",
            "AWS_SECRET_ACCESS_KEY",
            "MY_PAT",
            "AUTH",
        ] {
            assert!(looks_secret(s), "{s}");
        }
        for s in [
            "PORT",
            "NODE_ENV",
            "PATH",
            "KEYBOARD_LAYOUT_X",
            "PATTERN",
            "AUTHOR",
        ] {
            assert!(!looks_secret(s), "{s}");
        }
    }

    #[test]
    fn the_built_in_templates_are_valid_and_have_names() {
        let t = builtin_templates();
        assert!(t.len() >= 4);
        for t in &t {
            let c =
                store::parse_and_validate(&t.text).unwrap_or_else(|e| panic!("{}: {e:#}", t.id));
            assert_eq!(c.spaces.len(), 1, "{}", t.id);
            assert!(
                !t.name.is_empty() && t.name != t.id && !t.description.is_empty(),
                "{}",
                t.id
            );
            assert!(t.builtin);
        }
        assert_eq!(
            t.iter().find(|t| t.id == "node").unwrap().name,
            "Node project"
        );
    }

    #[test]
    fn a_template_is_found_by_id_or_name() {
        let all = builtin_templates();
        for wanted in ["node", "NODE", "Node project", "node project"] {
            assert_eq!(find_template(&all, wanted).unwrap().id, "node", "{wanted}");
        }
        assert!(find_template(&all, "nothing like it").is_none());
    }

    #[test]
    fn a_space_from_a_template() {
        let mut c = Config::default();
        let t = builtin_templates()
            .into_iter()
            .find(|t| t.id == "node")
            .unwrap();
        let (s, notes) =
            space_from_template(&c, &t, "shop", Some("Shop"), Some(r"~\code\shop")).unwrap();
        assert!(notes.is_empty());
        assert_eq!(
            (s.id.as_str(), s.name.as_deref(), s.folder.as_deref()),
            ("shop", Some("Shop"), Some(r"~\code\shop"))
        );
        assert_eq!(
            s.panes.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["dev", "tests", "claude", "shell"]
        );
        c.spaces.push(s);
        assert!(
            space_from_template(&c, &t, "shop", None, None).is_err(),
            "the id is taken"
        );
    }

    #[test]
    fn your_own_templates_are_listed_and_can_replace_a_built_in_one() {
        let dir = std::env::temp_dir().join(format!("agentdeck-tpl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let shared = export_space(&cfg(), "api", r"C:\Users\ada").unwrap();
        let id = save_template(&dir, "My API stack", &shared.text).unwrap();
        assert_eq!(id, "my-api-stack");
        let all = all_templates(&dir);
        let mine = all.iter().find(|t| t.id == "my-api-stack").unwrap();
        assert!(!mine.builtin && mine.name == "My API stack");
        // not a space file: ignored
        std::fs::write(templates_dir(&dir).join("junk.toml"), "x = 1").unwrap();
        assert!(all_templates(&dir).iter().all(|t| t.id != "junk"));
        // the same name as a built-in one replaces it
        save_template(&dir, "node", &shared.text).unwrap();
        let all = all_templates(&dir);
        assert_eq!(all.iter().filter(|t| t.id == "node").count(), 1);
        assert!(!all.iter().find(|t| t.id == "node").unwrap().builtin);
        remove_template(&dir, "node").unwrap();
        assert!(
            all_templates(&dir)
                .iter()
                .find(|t| t.id == "node")
                .unwrap()
                .builtin
        );
        assert!(
            remove_template(&dir, "python").is_err(),
            "built-in ones cannot be removed"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn importing_gives_new_ids_and_a_folder_and_keeps_profiles_you_have() {
        let shared = export_space(&cfg(), "api", r"C:\Users\ada").unwrap();
        let mut me = store::parse_and_validate(
            "[profiles.work]\nCLAUDE_CONFIG_DIR = 'D:\\mine'\n[[spaces]]\nid = \"api\"\n",
        )
        .unwrap();
        let r = import_spaces(
            &mut me,
            &shared.text,
            &ImportOpts {
                id: None,
                folder: Some(r"D:\code\api"),
            },
        )
        .unwrap();
        assert_eq!(r.ids, vec!["api-2"], "api was taken");
        assert_eq!(me.spaces[1].folder.as_deref(), Some(r"D:\code\api"));
        assert_eq!(
            me.profiles["work"]["CLAUDE_CONFIG_DIR"], r"D:\mine",
            "your profile is not touched"
        );
        assert!(r.notes.is_empty());
        let r = import_spaces(
            &mut me,
            &shared.text,
            &ImportOpts {
                id: Some("fresh"),
                folder: None,
            },
        )
        .unwrap();
        assert_eq!(r.ids, vec!["fresh"]);
        // not a space file
        assert!(import_spaces(&mut me, "x = 1", &ImportOpts::default()).is_err());
        assert!(import_spaces(&mut me, "version = 1\n", &ImportOpts::default()).is_err());
    }
}
