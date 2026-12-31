//! Data-only package importer. Archive entries never become filesystem paths.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read},
    path::Path,
};

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub layout: Value,
    #[serde(default)]
    pub palettes: BTreeMap<String, Value>,
    #[serde(default)]
    pub modules: BTreeMap<String, String>,
    #[serde(default)]
    pub backgrounds: BTreeMap<String, String>,
    #[serde(default)]
    pub license: Option<String>,
}
pub fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
pub fn kind(v: &Value) -> &str {
    if v["content"]["tab"].is_string() {
        "workspace"
    } else {
        v["content"]["mod"]
            .as_str()
            .or_else(|| v["component"].as_str())
            .unwrap_or("")
    }
}
pub fn native(k: &str) -> bool {
    matches!(
        k,
        "files"
            | "changes"
            | "workspace"
            | "terminal"
            | "spaces"
            | "agents"
            | "tabs"
            | "status"
            | "workspace-chrome"
            | "fellowship"
            | "fellowship-status"
            | "terminals-bar"
    )
}
impl Package {
    /// Reserve the live terminal for the host.
    pub fn runs_script(&self, key: &str) -> bool {
        !matches!(key, "workspace" | "terminal")
            && self.modules.contains_key(&format!("{key}/main.js"))
    }

    pub fn background(&self, dark: bool) -> Option<(&str, &str)> {
        let path = self.layout["background"]["image"].as_str()?;
        let mut key = path.to_owned();
        if let Some((dir, "light.png" | "dark.png")) = path.rsplit_once('/') {
            key = format!("{dir}/{}.png", if dark { "dark" } else { "light" });
        }
        let (k, v) = self
            .backgrounds
            .get_key_value(&key)
            .or_else(|| self.backgrounds.get_key_value(path))?;
        Some((k, v))
    }
    pub fn decode_background(encoded: &str) -> Option<Vec<u8>> {
        STANDARD.decode(encoded).ok()
    }
    pub fn check(&self) -> Result<Value> {
        let mut ids = BTreeSet::new();
        let mut mods = BTreeSet::new();
        let mut todo = vec![(&self.layout, 0)];
        let mut hosts = 0;
        let mut custom = 0;
        while let Some((v, d)) = todo.pop() {
            ensure!(d <= 20 && ids.len() < 256, "layout too complex");
            let id = v["id"].as_str().context("each node needs an id")?;
            ensure!(valid(id) && ids.insert(id), "invalid or duplicate id {id}");
            for n in [
                &v["gap"],
                &v["min"],
                &v["max"],
                &v["size"]["px"],
                &v["size"]["weight"],
            ] {
                if !n.is_null() {
                    ensure!(
                        n.as_f64().is_some_and(|x| (0.0..=16384.).contains(&x)),
                        "invalid geometry on {id}"
                    );
                }
            }
            if let (Some(lo), Some(hi)) = (v["min"].as_f64(), v["max"].as_f64()) {
                ensure!(lo <= hi, "invalid min/max on {id}");
            }
            match v["type"].as_str() {
                Some("row" | "column" | "stack") => {
                    let children = v["children"].as_array().context("missing children")?;
                    ensure!(children.len() <= 128, "too many children");
                    for child in children {
                        todo.push((child, d + 1));
                    }
                }
                Some("block") => {
                    ensure!(
                        v.get("children").is_none(),
                        "block {id} cannot contain children"
                    );
                    let k = kind(v);
                    ensure!(valid(k), "missing or invalid block component at {id}");
                    if matches!(k, "workspace" | "terminal") {
                        hosts += 1;
                    }
                    if !native(k) {
                        custom += 1;
                    }
                    mods.insert(k);
                }
                _ => anyhow::bail!("unsupported node type at {id}"),
            }
        }
        ensure!(custom <= 12, "maximum of 12 script blocks");
        ensure!(hosts <= 1, "only one active terminal host is supported");
        ensure!(
            self.modules.len() <= 256
                && self.modules.values().map(String::len).sum::<usize>() <= 4_000_000,
            "too much script data"
        );
        let mut report = BTreeMap::new();
        for k in mods {
            let mode = if self.runs_script(k) {
                "JavaScript (checked at render)"
            } else if native(k) {
                "native adapter"
            } else {
                "missing"
            };
            report.insert(k, mode);
        }
        Ok(json!({"nodes":ids.len(),"components":report}))
    }
}
fn collect(
    dir: &Path,
    prefix: &str,
    files: &mut BTreeMap<String, String>,
    depth: u8,
) -> Result<()> {
    ensure!(depth < 8, "too many subdirectories");
    if !dir.is_dir() {
        return Ok(());
    }
    ensure!(!dir.symlink_metadata()?.is_symlink(), "symlink directory");
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        let ty = e.file_type()?;
        let name = e.file_name().to_string_lossy().to_string();
        let key = format!("{prefix}{name}");
        if ty.is_dir() {
            collect(&e.path(), &format!("{key}/"), files, depth + 1)?;
        } else if ty.is_file()
            && (name.ends_with(".js") || name.ends_with(".svg") || name.ends_with(".png"))
        {
            ensure!(
                files.len() < 256
                    && e.metadata()?.len() < 1_000_000
                    && files.values().map(String::len).sum::<usize>()
                        + e.metadata()?.len() as usize
                        <= 4_000_000,
                "script size limit"
            );
            if name.ends_with(".png") {
                files.insert(key, STANDARD.encode(fs::read(e.path())?));
            } else {
                files.insert(key, fs::read_to_string(e.path())?);
            }
        }
    }
    Ok(())
}
fn archive_root<'a>(path: &'a str, suffix: &str, sub: &str) -> Option<&'a str> {
    let root = path.strip_suffix(suffix)?;
    if !root.is_empty() && !root.ends_with('/') {
        return None;
    }
    if !sub.is_empty() {
        // A GitHub codeload archive has exactly one repository wrapper directory.
        let (_, folder) = root.strip_suffix('/')?.split_once('/')?;
        if folder != sub {
            return None;
        }
    }
    Some(root)
}

fn archive(bytes: Vec<u8>, name: &str, sub: &str) -> Result<Package> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() <= 10000, "archive too large");
    let suffix = format!("layouts/{name}.json");
    let mut candidates = zip
        .file_names()
        .flatten()
        .filter_map(|path| archive_root(&path, &suffix, sub).map(str::to_owned));
    let root = candidates
        .next()
        .context("layout not found in archive")?
        .to_owned();
    ensure!(
        candidates.next().is_none(),
        "ambiguous layout in archive, select a specific package folder"
    );

    drop(candidates);
    let root = root.as_str();
    let mut modules = BTreeMap::new();
    let mut layout = Value::Null;
    let mut palettes = BTreeMap::new();
    let mut license = None;
    let mut backgrounds = BTreeMap::new();
    let mut remaining = 5_000_000usize;
    for i in 0..zip.len() {
        let mut item = zip.by_index(i)?;
        let full = item.name()?.to_string();
        let parent_license = full == format!("{}/LICENSE", root.split('/').next().unwrap_or(""))
            && license.is_none();
        let Some(path) = full
            .strip_prefix(root)
            .map(String::from)
            .or_else(|| parent_license.then(|| "LICENSE".to_owned()))
        else {
            continue;
        };
        if (path.starts_with("backgrounds/") || path.starts_with("mods/")) && path.ends_with(".png")
        {
            ensure!(
                item.size() <= 3_000_000 && item.enclosed_name().is_some(),
                "invalid wallpaper"
            );
            let mut data = Vec::new();
            (&mut item).take(3_000_001).read_to_end(&mut data)?;
            ensure!(
                data.len() <= remaining && data.len() <= 3_000_000,
                "wallpaper budget exceeded"
            );
            remaining -= data.len();
            backgrounds.insert(path, STANDARD.encode(data));
            continue;
        }
        let palette = path
            .strip_prefix("themes/")
            .and_then(|s| s.strip_suffix(".json"))
            .filter(|s| valid(s));
        if palette.is_none()
            && path != suffix
            && path != "LICENSE"
            && !(path.starts_with("mods/") && (path.ends_with(".js") || path.ends_with(".svg")))
        {
            continue;
        }
        ensure!(
            item.enclosed_name().is_some() && item.size() <= 1_000_000,
            "invalid archive entry"
        );
        let mut text = String::new();
        (&mut item).take(1_000_001).read_to_string(&mut text)?;
        ensure!(text.len() <= remaining, "archive data limit");
        remaining -= text.len();
        if let Some(name) = palette {
            palettes.insert(name.to_owned(), serde_json::from_str(&text)?);
        } else if path == suffix {
            layout = serde_json::from_str(&text)?
        } else if path == "LICENSE" {
            license = Some(text)
        } else {
            modules.insert(path[5..].to_string(), text);
        }
    }
    Ok(Package {
        layout,
        backgrounds,
        palettes,
        modules,
        license,
    })
}
/// The archive address and package subfolder for `owner/repo` (the default branch, whatever
/// its name) or `owner/repo/tree/<branch>[/<folder>...]`.
fn github_zip(url: &str) -> Result<(String, String)> {
    let parts: Vec<_> = url.trim_end_matches('/').split('/').collect();
    ensure!(
        (parts.len() == 2 || parts.len() >= 4 && parts[2] == "tree")
            && parts.iter().all(|s| valid(s)),
        "expected a GitHub repo or tree URL"
    );
    let base = format!("https://codeload.github.com/{}/{}/zip", parts[0], parts[1]);
    Ok(match parts.get(3) {
        Some(branch) => (format!("{base}/refs/heads/{branch}"), parts[4..].join("/")),
        None => (format!("{base}/HEAD"), String::new()),
    })
}
pub fn install(home: &Path, name: &str, source: &str) -> Result<Value> {
    ensure!(valid(name) && name != "default", "invalid layout name");
    let dir = home.join("layouts");
    fs::create_dir_all(&dir)?;
    let out = dir.join(format!("{name}.json"));
    ensure!(
        !out.exists(),
        "a layout called {name} is already installed (layouts/{name}.json)"
    );
    let src = Path::new(source);
    let pkg = if let Some(url) = source.strip_prefix("https://github.com/") {
        let (url, sub) = github_zip(url)?;
        let mut data = Vec::new();
        ureq::get(url)
            .call()?
            .into_body()
            .into_reader()
            .take(32_000_001)
            .read_to_end(&mut data)?;
        ensure!(data.len() <= 32_000_000, "download too large");
        archive(data, name, &sub)?
    } else if src.is_file() && source.ends_with(".zip") {
        ensure!(src.metadata()?.len() <= 32_000_000, "archive too large");
        archive(fs::read(src)?, name, "")?
    } else {
        let file = if src.is_dir() {
            src.join("layouts").join(format!("{name}.json"))
        } else {
            src.to_owned()
        };
        if src.is_dir() {
            ensure!(
                file.canonicalize()?.starts_with(src.canonicalize()?),
                "layout outside package"
            );
        }
        ensure!(
            file.is_file() && file.metadata()?.len() <= 8_000_000,
            "invalid layout file or size"
        );
        let data: Value =
            serde_json::from_str(fs::read_to_string(file)?.trim_start_matches('\u{feff}'))?;
        if data.get("layout").is_some() {
            serde_json::from_value(data)?
        } else {
            let mut backgrounds = BTreeMap::new();
            let mut modules = BTreeMap::new();
            let mut license = None;
            let mut palettes = BTreeMap::new();
            if src.is_dir() {
                if let Some(path) = data["background"]["image"].as_str().filter(|s| {
                    s.starts_with("backgrounds/")
                        && s.ends_with(".png")
                        && s.split('/')
                            .all(|p| valid(p.strip_suffix(".png").unwrap_or(p)))
                }) {
                    let dir = src.canonicalize()?;
                    let parent = path.rsplit_once('/').unwrap().0;
                    for key in [
                        path.to_owned(),
                        format!("{parent}/light.png"),
                        format!("{parent}/dark.png"),
                    ] {
                        if let Ok(f) = dir.join(&key).canonicalize() {
                            if f.starts_with(&dir)
                                && f.is_file()
                                && f.metadata()?.len() <= 3_000_000
                            {
                                backgrounds.insert(key, STANDARD.encode(fs::read(f)?));
                            }
                        }
                    }
                }
                collect(&src.join("mods"), "", &mut modules, 0)?;
                for key in [
                    &data["theme"],
                    &data["theme"]["light"],
                    &data["theme"]["dark"],
                ] {
                    if let Some(name) = key.as_str().filter(|s| valid(s)) {
                        let file = src.join("themes").join(format!("{name}.json"));
                        if file.is_file()
                            && file.canonicalize()?.starts_with(src.canonicalize()?)
                            && !file.is_symlink()
                            && file.metadata()?.len() <= 1_000_000
                        {
                            palettes
                                .insert(name.to_owned(), serde_json::from_slice(&fs::read(file)?)?);
                        }
                    }
                }
                let path = src.join("LICENSE");
                if path.is_file()
                    && path.canonicalize()?.starts_with(src.canonicalize()?)
                    && path.metadata()?.len() < 64_000
                {
                    license = Some(fs::read_to_string(path)?);
                }
            }
            Package {
                layout: data,
                backgrounds,
                palettes,
                modules,
                license,
            }
        }
    };
    let report = pkg.check()?;
    let data = serde_json::to_vec_pretty(&pkg)?;
    ensure!(data.len() <= 8_000_000, "package too large");
    use std::io::Write;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&out)?
        .write_all(&data)?;
    Ok(json!({"installed":name,"path":out,"report":report,"active":false}))
}
pub fn load(home: &Path, name: &str) -> Result<Package> {
    ensure!(valid(name), "invalid layout name");
    let path = home.join("layouts").join(format!("{name}.json"));
    ensure!(path.metadata()?.len() <= 8_000_000, "layout too large");
    let pkg: Package = serde_json::from_slice(&fs::read(path)?)?;
    pkg.check()?;
    Ok(pkg)
}
pub fn active(home: &Path) -> String {
    fs::read_to_string(home.join("active-layout.txt"))
        .unwrap_or_else(|_| "default".into())
        .trim()
        .to_owned()
}
pub fn list(home: &Path) -> Vec<String> {
    let mut names = vec!["default".into()];
    if let Ok(entries) = fs::read_dir(home.join("layouts")) {
        for entry in entries.flatten() {
            if let Some(name) = entry
                .file_name()
                .to_string_lossy()
                .strip_suffix(".json")
                .filter(|n| valid(n))
            {
                names.push(name.to_owned())
            }
        }
    }
    names.sort();
    names
}
pub fn select(home: &Path, name: &str) -> Result<()> {
    if name != "default" {
        load(home, name)?;
    }
    crate::store::write_atomic(&home.join("active-layout.txt"), name)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn background_follows_mode() {
        let pkg:Package=serde_json::from_value(json!({"layout":{"background":{"image":"art/light.png"}},"backgrounds":{"art/light.png":"YQ==","art/dark.png":"Yg=="}})).unwrap();
        assert_eq!(
            Package::decode_background(pkg.background(true).unwrap().1).unwrap(),
            b"b"
        );
        assert_eq!(pkg.background(false).unwrap().0, "art/light.png");
    }
    #[test]
    fn package_lifecycle() {
        let home = std::env::temp_dir().join(format!(
            "deck-layout-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let src = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/pulse");
        let report = install(&home, "pulse", src).unwrap();
        assert_eq!(report["report"]["nodes"], 8);
        assert_eq!(active(&home), "default");
        assert!(install(&home, "pulse", src).is_err());
        assert!(install(&home, "../escape", src).is_err());
        select(&home, "pulse").unwrap();
        assert_eq!(active(&home), "pulse");
        assert!(select(&home, "missing").is_err());
        assert_eq!(active(&home), "pulse");
        select(&home, "default").unwrap();
        fs::remove_file(home.join("layouts/pulse.json")).unwrap();
        fs::remove_file(home.join("active-layout.txt")).unwrap();
        fs::remove_dir(home.join("layouts")).unwrap();
        fs::remove_dir(home).unwrap();
    }
    #[test]
    fn bundled_scripts_override_generic_adapters() {
        let pkg:Package=serde_json::from_value(json!({"layout":{"type":"block","id":"test","component":"status"},"modules":{"status/main.js":"export default ()=>42","terminal/main.js":"export default ()=>42"}})).unwrap();
        assert!(pkg.runs_script("status"));
        assert!(!pkg.runs_script("terminal"));
        assert_eq!(
            pkg.check().unwrap()["components"]["status"],
            "JavaScript (checked at render)"
        );
    }
    #[test]
    fn a_repo_address_uses_its_default_branch() {
        let (url, sub) = github_zip("acme/layouts").unwrap();
        assert_eq!(url, "https://codeload.github.com/acme/layouts/zip/HEAD");
        assert_eq!(sub, "");
        let (url, sub) = github_zip("acme/layouts/tree/master/neon/").unwrap();
        assert_eq!(
            url,
            "https://codeload.github.com/acme/layouts/zip/refs/heads/master"
        );
        assert_eq!(sub, "neon");
        assert!(github_zip("acme/layouts/blob/main").is_err());
        assert!(github_zip("acme/../x").is_err());
    }
    #[test]
    fn archive_paths_match_whole_components() {
        let suffix = "layouts/example.json";
        assert_eq!(archive_root(suffix, suffix, ""), Some(""));
        assert_eq!(
            archive_root("root/old-layouts/example.json", suffix, ""),
            None
        );
        assert_eq!(
            archive_root("root/other-phone/layouts/example.json", suffix, "phone"),
            None
        );
        assert_eq!(
            archive_root("root/dev/phone/layouts/example.json", suffix, "dev/phone"),
            Some("root/dev/phone/")
        );
    }
    #[test]
    fn reject_duplicates_and_invalid_sizes() {
        for body in [
            json!({"type":"block","id":"x","component":"workspace","children":[{"type":"block","id":"y","component":"status"}]}),
            json!({"type":"row","id":"x","children":[{"id":"x","type":"block","component":"spaces"}]}),
            json!({"type":"block","id":"x","component":"spaces","size":{"weight":-1}}),
            json!({"type":"unknown","id":"x"}),
        ] {
            let pkg: Package = serde_json::from_value(json!({"layout":body})).unwrap();
            assert!(pkg.check().is_err());
        }
    }
}
