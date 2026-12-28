//! Finding things in console text: links (URLs and file paths) and search matches.
//! Works on one character per terminal cell, so positions are columns.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

/// Something Ctrl+click can open.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    Url(String),
    /// A file or folder as written (maybe relative), with the line it pointed at, if any.
    Path {
        path: String,
        line: Option<u32>,
    },
}

/// A link found in a line of text: `start..end` are character positions.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub link: Link,
}

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b(?:https?|file|chrome|edge|brave|vivaldi|opera)://[^\s<>"'`]+"#).unwrap()
});
/// A word that could be a path: no spaces, quotes or brackets.
static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[A-Za-z0-9_.\-/\\:~@+#%=]+"#).unwrap());
/// `path:line`, `path:line:col` (also `path:line:` as some tools print it).
static LINE_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^(.+?)(?::(\d+))?(?::\d+)?:?$"#).unwrap());
/// `(line)` or `(line,col)` right after a path, as MSVC and TypeScript print it.
static PAREN_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\((\d+)(?:,\d+)?\)"#).unwrap());
static EXTENSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[A-Za-z_\-][^/\\]*\.[A-Za-z][A-Za-z0-9]{0,7}$"#).unwrap());

/// Byte offset → character position in `s`.
fn char_pos(s: &str, byte: usize) -> usize {
    s[..byte].chars().count()
}

/// Links in a line of text, in order.
pub fn find_links(chars: &[char]) -> Vec<Found> {
    let s: String = chars.iter().collect();
    let mut out: Vec<Found> = Vec::new();
    for m in URL.find_iter(&s) {
        let mut url = m.as_str();
        // sentence punctuation and closing brackets that the URL doesn't open itself
        while let Some(last) = url.chars().last() {
            let unbalanced = |open: char, close: char| {
                last == close && url.matches(open).count() < url.matches(close).count()
            };
            if ".,;:!?".contains(last) || unbalanced('(', ')') || unbalanced('[', ']') {
                url = &url[..url.len() - last.len_utf8()];
            } else {
                break;
            }
        }
        let start = char_pos(&s, m.start());
        out.push(Found {
            start,
            end: start + url.chars().count(),
            link: Link::Url(url.to_string()),
        });
    }
    for m in WORD.find_iter(&s) {
        let (b0, b1) = (m.start(), m.end());
        let start = char_pos(&s, b0);
        if out
            .iter()
            .any(|f| start < f.end && f.start < char_pos(&s, b1))
        {
            continue; // part of a URL
        }
        let word = m.as_str().trim_end_matches(['.', ',', ':']);
        let Some(c) = LINE_SUFFIX.captures(word) else {
            continue;
        };
        let path = c.get(1).map_or("", |p| p.as_str());
        let mut line = c.get(2).and_then(|l| l.as_str().parse().ok());
        let mut end = start + word.chars().count();
        if line.is_none() {
            if let Some(p) = PAREN_LINE.captures(&s[b0 + word.len()..]) {
                line = p.get(1).and_then(|l| l.as_str().parse().ok());
                end += p.get(0).map_or(0, |x| x.as_str().chars().count());
            }
        }
        let looks_like_path = path.contains(['/', '\\']) || EXTENSION.is_match(path);
        if !looks_like_path || path.chars().all(|c| c.is_ascii_digit() || c == '.') {
            continue;
        }
        out.push(Found {
            start,
            end,
            link: Link::Path {
                path: path.to_string(),
                line,
            },
        });
    }
    out.sort_by_key(|f| f.start);
    out
}

/// The link at character `col`, if there is one.
pub fn link_at(chars: &[char], col: usize) -> Option<Found> {
    find_links(chars)
        .into_iter()
        .find(|f| f.start <= col && col < f.end)
}

/// A path as printed, made real: relative to `cwd`; `a/` and `b/` (git diffs) dropped if
/// needed. `None` when nothing exists there.
pub fn resolve(path: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    let try_one = |p: &str| -> Option<PathBuf> {
        let p = Path::new(p);
        let full = if p.is_absolute() {
            p.to_path_buf()
        } else {
            cwd?.join(p)
        };
        full.exists().then_some(full)
    };
    try_one(path).or_else(|| {
        path.strip_prefix("a/")
            .or_else(|| path.strip_prefix("b/"))
            .and_then(try_one)
    })
}

/// A full Windows path with spaces in it ("C:\Users\me\My Project\notes.txt"), around `col`:
/// from a drive (`C:\`) or share (`\\server\`) start before it to the longest stretch that
/// `exists`, ending at a space or the end and reaching past `col`, with a `:line[:col]` or
/// `(line[,col])` after it taken off (and given back). A stretch the path visibly goes on from
/// (the next word has a `\`) isn't taken: that would open a parent folder instead. Gives
/// (start, end, path, line).
pub fn spaced_path_at(
    text: &[char],
    col: usize,
    exists: impl Fn(&str) -> bool,
) -> Option<(usize, usize, String, Option<u32>)> {
    let bad = |c: char| matches!(c, '"' | '<' | '>' | '|' | '*' | '?' | '\n' | '\'' | '`');
    let sep = |c: char| c == '\\' || c == '/';
    // starts: `X:\` or `X:/`, or `\\server` where a word starts (not the `\\` of escaped
    // text like JSON's "C:\\Users": that would look for a server named Users on the network)
    let mut starts = Vec::new();
    for i in (0..=col.min(text.len().saturating_sub(1))).rev() {
        if bad(text[i]) {
            break;
        }
        let word_start =
            i == 0 || text[i - 1].is_whitespace() || matches!(text[i - 1], '(' | '[' | '=');
        let drive = i + 2 < text.len()
            && text[i].is_ascii_alphabetic()
            && text[i + 1] == ':'
            && sep(text[i + 2])
            && (i == 0 || !text[i - 1].is_alphanumeric());
        let share = word_start
            && i + 2 < text.len()
            && text[i] == '\\'
            && text[i + 1] == '\\'
            && text[i + 2].is_alphanumeric();
        // Linux and macOS: from the root ("/home/me/My Project/notes.txt")
        let root = !cfg!(windows) && word_start && text[i] == '/';
        if drive || share || root {
            starts.push(i);
        }
    }
    for start in starts {
        let stop = (start..text.len())
            .find(|&j| bad(text[j]))
            .unwrap_or(text.len());
        let mut ends: Vec<usize> = (start + 3..stop)
            .filter(|&j| text[j].is_whitespace() && !text[j - 1].is_whitespace())
            .collect();
        ends.push(stop);
        for &end in ends.iter().rev() {
            let raw: String = text[start..end].iter().collect();
            let (p, line) = split_line(raw.trim_end());
            let e = start + p.chars().count();
            if e <= col {
                continue;
            }
            // the path goes on in the next word ("My Project" then "other sites\x"): not here
            let next: String = text[end..stop]
                .iter()
                .skip_while(|c| c.is_whitespace())
                .take_while(|c| !c.is_whitespace())
                .collect();
            if end < stop && next.contains(sep) {
                continue;
            }
            if exists(&p) {
                return Some((start, e, p, line));
            }
            // "(C:\x\shot.png)": the closing bracket isn't part of it
            if p.ends_with(')') && p.matches('(').count() < p.matches(')').count() {
                let q = p[..p.len() - 1].to_string();
                if e - 1 > col && exists(&q) {
                    return Some((start, e - 1, q, line));
                }
            }
        }
    }
    None
}

/// A path relative to the console's folder with spaces in it, as agents print them
/// ("Space Race 3 (Gold Edition)/art/logo.png"), around `col`: the longest stretch with a `/` or
/// `\` and a space in it that `exists` (given the relative text), starting where a word starts
/// (or after a bracket or quote) and ending at a space, a bracket or the end. Gives (start, end,
/// relative path, line).
pub fn relative_spaced_path_at(
    text: &[char],
    col: usize,
    exists: impl Fn(&str) -> bool,
) -> Option<(usize, usize, String, Option<u32>)> {
    let bad = |c: char| matches!(c, '"' | '<' | '>' | '|' | '*' | '?' | '\n' | '`');
    if col >= text.len() || text[col].is_whitespace() {
        return None;
    }
    let lo = col.saturating_sub(160);
    let hi = (col + 160).min(text.len());
    let starts: Vec<usize> = (lo..=col)
        .filter(|&i| !text[i].is_whitespace() && !matches!(text[i], '(' | '[' | '\'' | '"'))
        .filter(|&i| {
            i == 0 || text[i - 1].is_whitespace() || matches!(text[i - 1], '(' | '[' | '\'' | '"')
        })
        .collect();
    let ends: Vec<usize> = (col + 1..=hi)
        .filter(|&j| {
            j == text.len()
                || text[j].is_whitespace()
                || matches!(text[j], ')' | ']' | '\'' | ',' | ';')
        })
        .collect();
    for &a in &starts {
        if (a..col).any(|k| bad(text[k])) {
            continue;
        }
        for &b in ends.iter().rev() {
            if (col..b).any(|k| bad(text[k])) {
                continue;
            }
            let raw: String = text[a..b].iter().collect();
            if !raw.contains(' ') || !raw.contains(['/', '\\']) {
                continue;
            }
            let (p, line) = split_line(raw.trim_end());
            let e = a + p.chars().count();
            if e <= col {
                continue;
            }
            if exists(&p) {
                return Some((a, e, p, line));
            }
        }
    }
    None
}

/// A path with `:line[:col]` or `(line[,col])` after it, and sentence punctuation: the path and
/// the line.
fn split_line(raw: &str) -> (String, Option<u32>) {
    let t = raw.trim_end_matches(['.', ',', ';']);
    static AFTER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(.*?)(?::(\d+)(?::\d+)?:?|\((\d+)(?:,\d+)?\):?)$").unwrap());
    if let Some(c) = AFTER.captures(t) {
        let line = c.get(2).or(c.get(3)).and_then(|m| m.as_str().parse().ok());
        if let (Some(p), Some(_)) = (c.get(1), line) {
            return (p.as_str().to_string(), line);
        }
    }
    (t.trim_end_matches([':', ')', ']']).to_string(), None)
}

/// Where `query` appears in `row`, ignoring case; non-overlapping, left to right.
pub fn find_in(row: &[char], query: &[char]) -> Vec<usize> {
    let low = |c: &char| c.to_lowercase().next().unwrap_or(*c);
    let q: Vec<char> = query.iter().map(low).collect();
    if q.is_empty() || q.len() > row.len() {
        return Vec::new();
    }
    let r: Vec<char> = row.iter().map(low).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + q.len() <= r.len() {
        if r[i..i + q.len()] == q[..] {
            out.push(i);
            i += q.len();
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaced_paths_carry_lines_and_skip_parents_and_escapes() {
        let on_disk = ["C:\\My Project\\src\\main.rs", "C:\\My Project"];
        let exists = |p: &str| on_disk.contains(&p);
        let text: Vec<char> = "error: C:\\My Project\\src\\main.rs:42:5: bad"
            .chars()
            .collect();
        let col = 12;
        let f = spaced_path_at(&text, col, exists).unwrap();
        assert_eq!((f.2.as_str(), f.3), (on_disk[0], Some(42)));
        // MSVC's (line,col)
        let text: Vec<char> = "C:\\My Project\\src\\main.rs(7,3): warning"
            .chars()
            .collect();
        assert_eq!(spaced_path_at(&text, 4, exists).unwrap().3, Some(7));
        // the path goes on past an existing parent ("My Project" then "other\\x"): no hit
        let text: Vec<char> = "C:\\My Project other\\x".chars().collect();
        assert!(spaced_path_at(&text, 4, exists).is_none());
        // JSON's escaped backslashes: no share start, so no network lookups
        let asked = std::cell::RefCell::new(Vec::new());
        let text: Vec<char> = "\"C:\\\\Users\\\\me x\"".chars().collect();
        let _ = spaced_path_at(&text, 5, |p| {
            asked.borrow_mut().push(p.to_string());
            false
        });
        assert!(
            asked.borrow().iter().all(|p| !p.starts_with("\\\\")),
            "{:?}",
            asked.borrow()
        );
    }

    #[test]
    fn paths_with_spaces() {
        let on_disk = ["C:\\Users\\me\\My Project\\other sites\\reddit pictures"];
        let exists = |p: &str| on_disk.contains(&p);
        let text: Vec<char> =
            "  paste this: C:\\Users\\me\\My Project\\other sites\\reddit pictures and go"
                .chars()
                .collect();
        let s: String = text.iter().collect();
        let col = s.find("Project").unwrap();
        let (a, b, p, _) = spaced_path_at(&text, col, exists).expect("found");
        assert_eq!(p, on_disk[0]);
        assert_eq!(text[a..b].iter().collect::<String>(), on_disk[0]);
        // clicked on the last word too
        let col = s.find("pictures").unwrap();
        assert_eq!(spaced_path_at(&text, col, exists).unwrap().2, on_disk[0]);
        // nothing there on disk: nothing
        assert!(spaced_path_at(&text, col, |_| false).is_none());
    }

    fn links(s: &str) -> Vec<(String, Link)> {
        let c: Vec<char> = s.chars().collect();
        find_links(&c)
            .into_iter()
            .map(|f| (c[f.start..f.end].iter().collect(), f.link))
            .collect()
    }

    fn path(p: &str, line: Option<u32>) -> Link {
        Link::Path {
            path: p.into(),
            line,
        }
    }

    #[test]
    fn urls() {
        assert_eq!(
            links("see https://example.com/a?b=1."),
            vec![(
                "https://example.com/a?b=1".into(),
                Link::Url("https://example.com/a?b=1".into())
            )]
        );
        // brackets around the URL are not part of it, ones inside it are
        assert_eq!(
            links("(https://en.wikipedia.org/wiki/Rust_(language))").len(),
            1
        );
        assert_eq!(
            links("(https://x.org/a)")[0].1,
            Link::Url("https://x.org/a".into())
        );
        // a browser's own pages (settings, flags…) are links too
        assert_eq!(
            links("Chrome: chrome://settings/security -> Use secure DNS")[0].1,
            Link::Url("chrome://settings/security".into())
        );
    }

    #[test]
    fn paths() {
        assert_eq!(
            links("error at src/main.rs:120:5: bad"),
            vec![("src/main.rs:120:5".into(), path("src/main.rs", Some(120)))]
        );
        assert_eq!(
            links(r"C:\proj\app.ts(12,3): error"),
            vec![(
                r"C:\proj\app.ts(12,3)".into(),
                path(r"C:\proj\app.ts", Some(12))
            )]
        );
        assert_eq!(
            links("Edited README.md."),
            vec![("README.md".into(), path("README.md", None))]
        );
        assert_eq!(
            links(r"cd C:\Users\x\proj"),
            vec![(r"C:\Users\x\proj".into(), path(r"C:\Users\x\proj", None))]
        );
    }

    #[test]
    fn not_paths() {
        // (words like "e.g." can look like file names: only ones that exist become links)
        assert!(links("version 0.1.26 is out today").is_empty());
        assert!(links("12:30 and 3.5").is_empty());
    }

    #[test]
    fn link_positions() {
        let c: Vec<char> = "go to a.rs:3 now".chars().collect();
        assert!(link_at(&c, 6).is_some());
        assert!(link_at(&c, 12).is_none());
        assert!(link_at(&c, 0).is_none());
    }

    #[test]
    fn search() {
        let row: Vec<char> = "Error: error ERROR".chars().collect();
        let q: Vec<char> = "error".chars().collect();
        assert_eq!(find_in(&row, &q), vec![0, 7, 13]);
        assert!(find_in(&row, &[]).is_empty());
    }

    #[test]
    fn a_path_in_brackets_leaves_the_bracket_out() {
        let t: Vec<char> = "Download it (C:/img/shot-a1.png)".chars().collect();
        let got = spaced_path_at(&t, 20, |p| p == "C:/img/shot-a1.png");
        assert_eq!(got.map(|g| g.2), Some("C:/img/shot-a1.png".to_string()));
    }

    #[test]
    fn finds_a_relative_path_with_spaces_and_brackets() {
        let t: Vec<char> = "  Full-resolution PNG (Space Race 3 (Gold Edition)/art/Logo-V13.png)"
            .chars()
            .collect();
        let want = "Space Race 3 (Gold Edition)/art/Logo-V13.png";
        for col in [27, 40, 60] {
            let got = relative_spaced_path_at(&t, col, |p| p == want);
            assert_eq!(got.map(|g| g.2), Some(want.to_string()), "at {col}");
        }
        // no space: the ordinary path finder's job
        let t: Vec<char> = "see art/logo.png".chars().collect();
        assert!(relative_spaced_path_at(&t, 6, |p| p == "art/logo.png").is_none());
    }
}
