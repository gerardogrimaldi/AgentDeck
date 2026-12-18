//! Files and folders dropped on the window (not on a console): folders become spaces,
//! AgentDeck configs bring their spaces, .bat/.cmd/.ps1 launchers are imported, theme files
//! are installed. Everything is shown first and only added on "Add".

use agentdeck_core::util::slugify;
use agentdeck_core::*;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Offer {
    pub spaces: Vec<Space>,
    /// Profiles from a dropped config that this one doesn't have yet.
    pub profiles: Vec<(String, std::collections::BTreeMap<String, String>)>,
    /// (theme name, file to copy into the themes folder)
    pub themes: Vec<(String, PathBuf)>,
    pub notes: Vec<String>,
}

impl Offer {
    pub fn is_empty(&self) -> bool {
        self.spaces.is_empty() && self.themes.is_empty() && self.profiles.is_empty()
    }
}

const PALETTE: [&str; 6] = [
    "#7E57C2", "#1565C0", "#2E7D32", "#CC7A00", "#00838F", "#AD1457",
];

/// Work out what the dropped paths would add to `cfg`.
pub fn offer(cfg: &Config, paths: &[PathBuf]) -> Offer {
    let mut o = Offer::default();
    for p in paths {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| p.display().to_string());
        if p.is_dir() {
            o.spaces.push(Space {
                id: slugify(&name),
                name: Some(name),
                folder: Some(p.display().to_string()),
                color: Some(PALETTE[(cfg.spaces.len() + o.spaces.len()) % PALETTE.len()].into()),
                ..Default::default()
            });
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "bat" | "cmd" | "ps1" => match import::import_file(p) {
                Ok(mut r) => {
                    if r.spaces.is_empty() {
                        o.notes.push(format!("{name}: nothing to import"));
                    }
                    o.spaces.append(&mut r.spaces);
                    o.notes.append(&mut r.notes);
                }
                Err(e) => o.notes.push(format!("{name}: {e:#}")),
            },
            "toml" => toml_file(cfg, p, &name, &mut o),
            _ => o.notes.push(format!(
                "{name}: not a folder, config, theme or launcher (drop it on a console to type its path)"
            )),
        }
    }
    o
}

fn toml_file(cfg: &Config, p: &Path, name: &str, o: &mut Offer) {
    let text = match std::fs::read_to_string(p) {
        Ok(t) => t,
        Err(e) => {
            o.notes.push(format!("{name}: {e}"));
            return;
        }
    };
    let table: toml::Table = match toml::from_str(&text) {
        Ok(t) => t,
        Err(e) => {
            o.notes.push(format!("{name}: not valid TOML ({e})"));
            return;
        }
    };
    if table.contains_key("spaces") {
        match store::parse_and_validate(&text) {
            Ok(other) => {
                o.spaces.extend(other.spaces);
                for (k, v) in other.profiles {
                    if !cfg.profiles.contains_key(&k) {
                        o.profiles.push((k, v));
                    }
                }
            }
            Err(e) => o.notes.push(format!("{name}: {e:#}")),
        }
    } else if table.contains_key("colors") || table.contains_key("extends") {
        let theme = p
            .file_stem()
            .map(|s| slugify(&s.to_string_lossy()))
            .unwrap_or_else(|| "dropped".into());
        o.themes.push((theme, p.to_path_buf()));
    } else {
        o.notes
            .push(format!("{name}: not an AgentDeck config or theme"));
    }
}

/// Add the offer to `cfg`; ids already taken get -2, -3…; returns the new space ids.
pub fn apply(cfg: &mut Config, o: &Offer) -> Vec<String> {
    let mut added = Vec::new();
    for s in &o.spaces {
        let mut s = s.clone();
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
        added.push(s.id.clone());
        cfg.spaces.push(s);
    }
    for (k, v) in &o.profiles {
        cfg.profiles.entry(k.clone()).or_insert_with(|| v.clone());
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_configs_and_themes() {
        let dir = std::env::temp_dir().join(format!("adtest-drop-{}", std::process::id()));
        let proj = dir.join("My Project");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(
            dir.join("shared.toml"),
            "version = 1\n[[spaces]]\nid = \"api\"\n[[spaces.panes]]\nid = \"sh\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("Sunset.toml"),
            "extends = \"midnight\"\n[colors]\naccent = \"#FF8800\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("notes.txt"), "hi").unwrap();
        let mut cfg = Config::default();
        cfg.spaces.push(Space {
            id: "api".into(),
            ..Default::default()
        });
        let o = offer(
            &cfg,
            &[
                proj.clone(),
                dir.join("shared.toml"),
                dir.join("Sunset.toml"),
                dir.join("notes.txt"),
            ],
        );
        assert_eq!(o.spaces.len(), 2);
        assert_eq!(o.spaces[0].id, "my-project");
        assert_eq!(
            o.spaces[0].folder.as_deref(),
            Some(proj.display().to_string().as_str())
        );
        assert_eq!(o.themes.len(), 1);
        assert_eq!(o.themes[0].0, "sunset");
        assert_eq!(o.notes.len(), 1, "{:?}", o.notes);
        let added = apply(&mut cfg, &o);
        assert_eq!(added, ["my-project", "api-2"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
