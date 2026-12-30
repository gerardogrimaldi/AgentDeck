//! How often each skill and MCP server was used, counted from Claude Code's conversation files
//! (`<login>/projects/*/*.jsonl`) of the last 30 days. Only the names of the tools are read;
//! what was said stays where it is. Those files are large, so what was counted is kept (in
//! `state/tool-use.json`) and a file is read again only when it changed.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Uses {
    pub skills: HashMap<String, u32>,
    pub servers: HashMap<String, u32>,
}

#[derive(Serialize, Deserialize)]
struct Seen {
    size: u64,
    changed: u64,
    uses: Uses,
}

/// A skill's name without the plugin it is called through ("anthropic-skills:xlsx" is "xlsx").
fn bare(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn count(line: &str, into: &mut Uses) {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let Some(blocks) = v["message"]["content"].as_array() else {
        return;
    };
    for b in blocks.iter().filter(|b| b["type"] == "tool_use") {
        let name = b["name"].as_str().unwrap_or("");
        if name == "Skill" {
            if let Some(s) = b["input"]["skill"].as_str() {
                *into.skills.entry(bare(s).to_string()).or_default() += 1;
            }
        } else if let Some(server) = name
            .strip_prefix("mcp__")
            .and_then(|r| r.split("__").next())
        {
            *into
                .servers
                .entry(crate::tools::server_key(server))
                .or_default() += 1;
        }
    }
}

fn read(path: &Path) -> Uses {
    let mut uses = Uses::default();
    let Ok(f) = std::fs::File::open(path) else {
        return uses;
    };
    let mut lines = std::io::BufReader::new(f);
    let mut line = Vec::new();
    loop {
        line.clear();
        match lines.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return uses,
            Ok(_) => {}
        }
        // most lines use no tool: don't parse them
        let text = String::from_utf8_lossy(&line);
        if text.contains("\"tool_use\"") {
            count(&text, &mut uses);
        }
    }
}

/// The uses of the last 30 days in these login folders. `cache`: where counted files are kept.
pub fn of(logins: &[PathBuf], cache: &Path) -> Uses {
    let mut seen: BTreeMap<String, Seen> = std::fs::read_to_string(cache)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let since = SystemTime::now() - Duration::from_secs(30 * 24 * 3600);
    let mut total = Uses::default();
    let mut dirty = false;
    for login in logins {
        let Ok(projects) = std::fs::read_dir(login.join("projects")) else {
            continue;
        };
        for project in projects.flatten() {
            let Ok(files) = std::fs::read_dir(project.path()) else {
                continue;
            };
            for f in files.flatten() {
                let path = f.path();
                if path.extension().is_none_or(|e| e != "jsonl") {
                    continue;
                }
                let Ok(meta) = f.metadata() else { continue };
                let Ok(modified) = meta.modified() else {
                    continue;
                };
                if modified < since {
                    continue;
                }
                let changed = modified
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                let key = path.to_string_lossy().to_string();
                let known = seen
                    .get(&key)
                    .is_some_and(|s| s.size == meta.len() && s.changed == changed);
                if !known {
                    let uses = read(&path);
                    seen.insert(
                        key.clone(),
                        Seen {
                            size: meta.len(),
                            changed,
                            uses,
                        },
                    );
                    dirty = true;
                }
                if let Some(s) = seen.get(&key) {
                    for (k, n) in &s.uses.skills {
                        *total.skills.entry(k.clone()).or_default() += n;
                    }
                    for (k, n) in &s.uses.servers {
                        *total.servers.entry(k.clone()).or_default() += n;
                    }
                }
            }
        }
    }
    if dirty {
        seen.retain(|k, _| Path::new(k).is_file());
        if let (Some(dir), Ok(text)) = (cache.parent(), serde_json::to_string(&seen)) {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(cache, text);
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_tools_by_name_and_reads_a_file_again_only_when_it_changed() {
        let root = std::env::temp_dir().join(format!("agentdeck-use-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("projects").join("p");
        std::fs::create_dir_all(&dir).unwrap();
        let call = |name: &str, input: &str| {
            format!(
                r#"{{"message":{{"content":[{{"type":"tool_use","name":"{name}","input":{input}}}]}}}}"#
            )
        };
        let file = dir.join("a.jsonl");
        let text = [
            call("Skill", r#"{"skill":"anthropic-skills:xlsx"}"#),
            call("mcp__claude_ai_Gmail__search", "{}"),
            call("mcp__claude_ai_Gmail__read", "{}"),
            call("Bash", "{}"),
            "not json \"tool_use\"".to_string(),
        ]
        .join("\n");
        std::fs::write(&file, &text).unwrap();
        let cache = root.join("cache.json");
        let logins = [root.clone()];
        let got = of(&logins, &cache);
        assert_eq!(got.skills["xlsx"], 1);
        assert_eq!(got.servers["claude_ai_gmail"], 2);
        assert_eq!(got.servers.len(), 1);
        assert_eq!(of(&logins, &cache), got);
        std::fs::write(
            &file,
            format!("{text}\n{}", call("Skill", r#"{"skill":"xlsx"}"#)),
        )
        .unwrap();
        assert_eq!(of(&logins, &cache).skills["xlsx"], 2);
        let _ = std::fs::remove_dir_all(&root);
    }
}
