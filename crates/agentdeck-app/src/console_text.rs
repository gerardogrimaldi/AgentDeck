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

static URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\b(?:https?|file)://[^\s<>"'`]+"#).unwrap());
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
/// from a drive (`C:\`) or share (`\\`) start before it to the longest stretch that `exists`,
/// ending at a space or the end and reaching past `col`. Gives (start, end, path). For text whose
/// path words alone don't exist (a path word stops at a space).
pub fn spaced_path_at(
    text: &[char],
    col: usize,
    exists: impl Fn(&str) -> bool,
) -> Option<(usize, usize, String)> {
    let bad = |c: char| matches!(c, '"' | '<' | '>' | '|' | '*' | '?' | '\n') || c == '`';
    // starts: `X:\` or `X:/`, or `\\`, at or before col, with nothing a path can't hold between
    let mut starts = Vec::new();
    for i in (0..=col.min(text.len().saturating_sub(1))).rev() {
        if bad(text[i]) {
            break;
        }
        let drive = i + 2 < text.len()
            && text[i].is_ascii_alphabetic()
            && text[i + 1] == ':'
            && matches!(text[i + 2], '\\' | '/')
            && (i == 0 || !text[i - 1].is_alphanumeric());
        let share = i + 1 < text.len()
            && text[i] == '\\'
            && text[i + 1] == '\\'
            && (i == 0 || text[i - 1] != '\\');
        if drive || share {
            starts.push(i);
        }
    }
    for start in starts {
        // ends: before a space or at the text's end (or a bad character), past col
        let mut stop = text.len();
        if let Some(b) = (start..text.len()).find(|&j| bad(text[j])) {
            stop = b;
        }
        let mut ends: Vec<usize> = (start + 3..stop)
            .filter(|&j| text[j].is_whitespace() && !text[j - 1].is_whitespace())
            .collect();
        ends.push(stop);
        for &end in ends.iter().rev() {
            let raw: String = text[start..end].iter().collect();
            let p = raw
                .trim_end()
                .trim_end_matches(['.', ',', ';', ':', ')', ']']);
            let e = start + p.chars().count();
            if e > col && exists(p) {
                return Some((start, e, p.to_string()));
            }
        }
    }
    None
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
    fn paths_with_spaces() {
        let on_disk = ["C:\\Users\\me\\My Project\\other sites\\reddit pictures"];
        let exists = |p: &str| on_disk.contains(&p);
        let text: Vec<char> =
            "  paste this: C:\\Users\\me\\My Project\\other sites\\reddit pictures and go"
                .chars()
                .collect();
        let s: String = text.iter().collect();
        let col = s.find("Project").unwrap();
        let (a, b, p) = spaced_path_at(&text, col, exists).expect("found");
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
}
