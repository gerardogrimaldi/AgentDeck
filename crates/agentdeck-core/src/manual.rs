//! The user manual (docs/MANUAL.md), built in: the window's help panel, `agentdeck manual`
//! and the MCP tool `get_manual` all read it from here, so it always matches the version.

/// The whole manual, Markdown.
pub const MANUAL: &str = include_str!("../../../docs/MANUAL.md");

/// One `## ` section of the manual.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: String,
    /// Its text, without the heading line.
    pub body: String,
}

impl Section {
    /// A short name for links and commands: "Tasks (worktrees)" → "tasks-worktrees".
    pub fn slug(&self) -> String {
        slug(&self.title)
    }
}

pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// The introduction (before the first section) and the sections, in order.
pub fn sections() -> (String, Vec<Section>) {
    split(MANUAL)
}

pub fn split(text: &str) -> (String, Vec<Section>) {
    let mut intro = String::new();
    let mut v: Vec<Section> = Vec::new();
    let mut in_code = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
        }
        if !in_code {
            if let Some(t) = line.strip_prefix("## ") {
                v.push(Section {
                    title: t.trim().to_string(),
                    body: String::new(),
                });
                continue;
            }
            if line.starts_with("# ") {
                continue; // the manual's own title
            }
        }
        let target = match v.last_mut() {
            Some(s) => &mut s.body,
            None => &mut intro,
        };
        target.push_str(line);
        target.push('\n');
    }
    for s in &mut v {
        s.body = s.body.trim().to_string();
    }
    (intro.trim().to_string(), v)
}

/// The section a word or phrase points to: its slug, the start of its title, or else the
/// first section that mentions it.
pub fn find(topic: &str) -> Option<Section> {
    let (_, all) = sections();
    let t = topic.trim().to_lowercase();
    if t.is_empty() {
        return None;
    }
    let ts = slug(&t);
    all.iter()
        .find(|s| s.slug() == ts)
        .or_else(|| all.iter().find(|s| s.slug().starts_with(&ts)))
        .or_else(|| all.iter().find(|s| s.title.to_lowercase().contains(&t)))
        .or_else(|| all.iter().find(|s| s.body.to_lowercase().contains(&t)))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_has_sections() {
        let (intro, all) = sections();
        assert!(!intro.is_empty());
        assert!(all.len() >= 8);
        assert!(all.iter().all(|s| !s.body.is_empty()));
        assert!(find("tabs").is_some());
        assert_eq!(
            find("worktree").map(|s| s.slug()),
            Some("tasks-worktrees".into())
        );
    }

    #[test]
    fn code_blocks_keep_their_hashes() {
        let (_, v) = split("## A\n```\n## not a heading\n```\n## B\nx\n");
        assert_eq!(v.len(), 2);
        assert!(v[0].body.contains("## not a heading"));
        assert_eq!(slug("Tasks (worktrees)"), "tasks-worktrees");
    }
}
