//! Keeping the config the same on several PCs: the config file, the themes and the templates live in
//! a folder that something else keeps in sync (OneDrive, Dropbox, a git repository), and each PC is
//! told where that folder is. What belongs to one PC stays on it: the state of the console process
//! and the phone page (ports, tokens, paired phones), the logs and the backups.
//!
//! Where each PC finds the folder is written to a file in its local app data (never synced), so
//! the folder can be somewhere else on each PC.

use crate::store::{self, Home, CONFIG_FILE};
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Copy the `.toml` files of `from` into `to` that `to` does not have yet.
fn copy_missing(from: &Path, to: &Path) -> Result<usize> {
    let Ok(rd) = fs::read_dir(from) else {
        return Ok(0);
    };
    let mut n = 0;
    for e in rd.filter_map(|e| e.ok()) {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("toml") || !p.is_file() {
            continue;
        }
        let dest = to.join(e.file_name());
        if !dest.exists() {
            fs::create_dir_all(to)?;
            fs::copy(&p, &dest).with_context(|| format!("copying {}", p.display()))?;
            n += 1;
        }
    }
    Ok(n)
}

/// A copy of the config this PC used, kept in its own backups folder before it is replaced.
fn keep_copy(home: &Home, file: &Path, why: &str) -> Result<Option<PathBuf>> {
    if !file.is_file() {
        return Ok(None);
    }
    let dir = home.backups_dir();
    fs::create_dir_all(&dir)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let dest = dir.join(format!("{why}-{stamp}.toml"));
    fs::copy(file, &dest)?;
    Ok(Some(dest))
}

/// Start using `folder` as the synced folder of this PC (`pointer` is the file that remembers it).
/// If it already has a config (made on another PC) that one is used, and this PC's is saved in its
/// backups; if not, this PC's config, themes and templates are copied into it.
pub fn use_folder(home: &Home, folder: &Path, pointer: &Path) -> Result<Vec<String>> {
    fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    let folder = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf());
    // what the config is now, and where
    let current_cfg = home.config_path();
    let current_themes = home.themes_dir();
    let current_templates = crate::share::templates_dir(home.shared_dir());
    if home.sync.as_deref() == Some(folder.as_path()) {
        bail!("this PC already uses {}", folder.display());
    }
    let theirs = folder.join(CONFIG_FILE);
    let mut notes = Vec::new();
    if theirs.is_file() {
        // another PC's config: it must be one that loads
        let text = fs::read_to_string(&theirs)?;
        store::parse_and_validate(&text)
            .with_context(|| format!("the config in {} is not valid", theirs.display()))?;
        if let Some(b) = keep_copy(home, &current_cfg, "before-sync")? {
            notes.push(format!("this PC's own config was saved as {}", b.display()));
        }
        notes.push(format!("using the config in {}", theirs.display()));
        // what this PC has that the folder does not: its custom themes and templates
        let t = copy_missing(&current_themes, &folder.join("themes"))?;
        let m = copy_missing(&current_templates, &crate::share::templates_dir(&folder))?;
        if t + m > 0 {
            notes.push(format!(
                "added {t} theme(s) and {m} template(s) of this PC to the folder"
            ));
        }
    } else {
        if current_cfg.is_file() {
            fs::copy(&current_cfg, &theirs)
                .with_context(|| format!("copying the config into {}", folder.display()))?;
        } else {
            fs::write(&theirs, store::render(&crate::model::Config::default())?)?;
        }
        let t = copy_missing(&current_themes, &folder.join("themes"))?;
        let m = copy_missing(&current_templates, &crate::share::templates_dir(&folder))?;
        notes.push(format!(
            "copied this PC's config, {t} theme(s) and {m} template(s) into {}",
            folder.display()
        ));
    }
    if let Some(parent) = pointer.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(pointer, folder.display().to_string())
        .with_context(|| format!("remembering the folder in {}", pointer.display()))?;
    notes.push("restart AgentDeck (the window and its console process) to use it".into());
    Ok(notes)
}

/// Stop syncing on this PC: its config, themes and templates become its own again (a copy of what
/// is in the synced folder), and the synced folder is left as it is for the other PCs.
pub fn stop(home: &Home, pointer: &Path) -> Result<Vec<String>> {
    let Some(folder) = home.sync.clone() else {
        bail!("this PC does not use a synced folder");
    };
    let mut notes = Vec::new();
    let local_cfg = home.dir.join(CONFIG_FILE);
    if let Some(b) = keep_copy(home, &local_cfg, "before-unsync")? {
        notes.push(format!(
            "the config this PC had was saved as {}",
            b.display()
        ));
    }
    fs::create_dir_all(&home.dir)?;
    let shared = folder.join(CONFIG_FILE);
    if shared.is_file() {
        fs::copy(&shared, &local_cfg)?;
    }
    let t = copy_missing(&folder.join("themes"), &home.dir.join("themes"))?;
    let m = copy_missing(
        &crate::share::templates_dir(&folder),
        &crate::share::templates_dir(&home.dir),
    )?;
    let _ = fs::remove_file(pointer);
    notes.push(format!(
        "this PC has its own config again (copied {t} theme(s) and {m} template(s)); {} is untouched",
        folder.display()
    ));
    notes.push("restart AgentDeck (the window and its console process) to use it".into());
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("agentdeck-sync-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn pc(root: &Path, name: &str) -> Home {
        let h = Home::at(root.join(name));
        h.ensure().unwrap();
        h
    }

    #[test]
    fn the_first_pc_puts_its_config_in_the_folder_and_the_second_uses_it() {
        let root = tmp("two");
        let folder = root.join("OneDrive").join("AgentDeck");
        let (p1, p2) = (root.join("p1.txt"), root.join("p2.txt"));

        // PC 1 has a space and a theme of its own
        let a = pc(&root, "pc1");
        fs::write(
            a.config_path(),
            "version = 1\n[[spaces]]\nid = \"api\"\nname = \"My API\"\n",
        )
        .unwrap();
        fs::write(a.themes_dir().join("mine.toml"), "colors = 1").unwrap();
        let notes = use_folder(&a, &folder, &p1).unwrap();
        assert!(
            notes.iter().any(|n| n.contains("copied this PC's config")),
            "{notes:?}"
        );
        assert!(
            folder.join(CONFIG_FILE).is_file() && folder.join("themes").join("mine.toml").is_file()
        );
        // it is read from the pointer now
        let a2 = Home {
            sync: read_sync_pointer_for_test(&p1),
            ..a.clone()
        };
        assert_eq!(
            a2.config_path(),
            folder.canonicalize().unwrap().join(CONFIG_FILE)
        );
        assert_eq!(a2.load().unwrap().spaces[0].id, "api");
        // a change made on PC 1 is a change in the folder, and nothing but the config is there
        let mut cfg = a2.load().unwrap();
        cfg.spaces[0].name = Some("Renamed".into());
        a2.save(&cfg).unwrap();
        let in_folder: Vec<String> = fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            in_folder
                .iter()
                .all(|n| ["agentdeck.toml", "themes", "templates"].contains(&n.as_str())),
            "{in_folder:?}"
        );
        assert!(a2.backups_dir().is_dir(), "backups stay on this PC");
        assert!(
            !a2.dir.join("state").exists() || !folder.join("state").exists(),
            "no state in the folder"
        );

        // PC 2 has its own config and a theme: it takes the folder's, keeps its own as a backup
        let b = pc(&root, "pc2");
        fs::write(b.config_path(), "version = 1\n[[spaces]]\nid = \"other\"\n").unwrap();
        fs::write(b.themes_dir().join("pc2theme.toml"), "colors = 2").unwrap();
        let notes = use_folder(&b, &folder, &p2).unwrap();
        assert!(notes.iter().any(|n| n.contains("saved as")), "{notes:?}");
        let b2 = Home {
            sync: read_sync_pointer_for_test(&p2),
            ..b.clone()
        };
        let cfg = b2.load().unwrap();
        assert_eq!(
            (
                cfg.spaces.len(),
                cfg.spaces[0].id.as_str(),
                cfg.spaces[0].name.as_deref()
            ),
            (1, "api", Some("Renamed"))
        );
        assert!(fs::read_dir(b.backups_dir()).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("before-sync")));
        assert!(
            folder.join("themes").join("pc2theme.toml").is_file(),
            "its custom theme is kept too"
        );
        assert!(folder.join("themes").join("mine.toml").is_file());
        // already using it
        assert!(use_folder(&b2, &folder, &p2).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    fn read_sync_pointer_for_test(p: &Path) -> Option<PathBuf> {
        store::read_sync_pointer(p)
    }

    #[test]
    fn a_config_that_does_not_load_is_refused_and_nothing_changes() {
        let root = tmp("bad");
        let folder = root.join("shared");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(CONFIG_FILE), "spaces = 3").unwrap();
        let a = pc(&root, "pc");
        let before = fs::read_to_string(a.config_path()).unwrap();
        let p = root.join("ptr.txt");
        assert!(use_folder(&a, &folder, &p).is_err());
        assert!(!p.exists(), "no pointer");
        assert_eq!(fs::read_to_string(a.config_path()).unwrap(), before);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stopping_gives_the_pc_its_own_copy_and_leaves_the_folder() {
        let root = tmp("stop");
        let folder = root.join("shared");
        let a = pc(&root, "pc");
        fs::write(a.config_path(), "version = 1\n[[spaces]]\nid = \"api\"\n").unwrap();
        let p = root.join("ptr.txt");
        use_folder(&a, &folder, &p).unwrap();
        let synced = Home {
            sync: store::read_sync_pointer(&p),
            ..a.clone()
        };
        // a change in the folder (made on another PC)
        fs::write(
            synced.config_path(),
            "version = 1\n[[spaces]]\nid = \"api\"\n[[spaces]]\nid = \"web\"\n",
        )
        .unwrap();
        stop(&synced, &p).unwrap();
        assert!(!p.exists());
        let own = Home::at(&a.dir);
        assert_eq!(
            own.load().unwrap().spaces.len(),
            2,
            "it has what the folder had"
        );
        assert!(
            folder.join(CONFIG_FILE).is_file(),
            "the folder is left for the others"
        );
        assert!(stop(&own, &p).is_err(), "not synced now");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_pointer_is_read_only_when_it_names_a_folder() {
        let root = tmp("ptr");
        let p = root.join("sync.txt");
        assert_eq!(store::read_sync_pointer(&p), None);
        fs::write(&p, root.join("nope").display().to_string()).unwrap();
        assert_eq!(
            store::read_sync_pointer(&p),
            None,
            "a folder that is not there"
        );
        fs::write(&p, "").unwrap();
        assert_eq!(store::read_sync_pointer(&p), None);
        fs::write(&p, format!("{}\n", root.display())).unwrap();
        assert_eq!(store::read_sync_pointer(&p), Some(root.clone()));
        let _ = fs::remove_dir_all(&root);
    }
}
