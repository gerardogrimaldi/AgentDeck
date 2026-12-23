//! A three-way merge of one file: the common base, ours and theirs, split into the ranges of the
//! base that one side or both change, and the result built from what is taken in each.
//!
//! Ported from RSCode's `merge_editor.rs` (https://github.com/rokartur/rscode, Apache-2.0), itself
//! a port of VS Code's merge editor model (mergeEditorModel.ts, modifiedBaseRange.ts, mapping.ts,
//! editing.ts; MIT). Kept: the ranges, the accept states and combining both sides; left out: the
//! editor's view zones, undo history and reading states back from an edited result.

use std::path::Path;

use anyhow::{bail, Context, Result};
use vscode_diff::{DiffAlgorithm, DiffOptions, LineRange, LineRangeMapping};

/// One side of the merge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// The checked out branch (git's stage 2).
    Ours,
    /// The branch merged in (git's stage 3).
    Theirs,
}

impl Input {
    pub fn other(self) -> Input {
        match self {
            Input::Ours => Input::Theirs,
            Input::Theirs => Input::Ours,
        }
    }
}

/// What the result takes for a range (`ModifiedBaseRangeState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Neither side: the base's lines.
    Base,
    Ours,
    Theirs,
    /// Both sides, `first`'s first; `smart` merges their changed characters when they don't
    /// overlap (else one side's lines after the other's).
    Both {
        first: Input,
        smart: bool,
    },
}

impl State {
    pub fn includes(self, input: Input) -> bool {
        match self {
            State::Both { .. } => true,
            State::Ours => input == Input::Ours,
            State::Theirs => input == Input::Theirs,
            State::Base => false,
        }
    }

    /// The state with one side taken or not (`withInputValue`).
    pub fn with_input(self, input: Input, value: bool) -> State {
        match (self, input) {
            (State::Base, Input::Ours) => {
                if value {
                    State::Ours
                } else {
                    self
                }
            }
            (State::Base, Input::Theirs) => {
                if value {
                    State::Theirs
                } else {
                    self
                }
            }
            (State::Ours, Input::Ours) | (State::Theirs, Input::Theirs) => {
                if value {
                    self
                } else {
                    State::Base
                }
            }
            (State::Ours, Input::Theirs) => {
                if value {
                    State::Both {
                        first: Input::Ours,
                        smart: true,
                    }
                } else {
                    State::Ours
                }
            }
            (State::Theirs, Input::Ours) => {
                if value {
                    State::Both {
                        first: Input::Theirs,
                        smart: true,
                    }
                } else {
                    State::Theirs
                }
            }
            (State::Both { .. }, _) if value => self,
            (State::Both { .. }, Input::Ours) => State::Theirs,
            (State::Both { .. }, Input::Theirs) => State::Ours,
        }
    }

    pub fn toggle(self, input: Input) -> State {
        self.with_input(input, !self.includes(input))
    }
}

/// `lines` in place of the base's `range`.
#[derive(Clone, Debug, PartialEq)]
pub struct LineEdit {
    pub range: LineRange,
    pub lines: Vec<String>,
}

/// A base range one side or both change, with where it is on each side and the diffs in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Range {
    pub base: LineRange,
    pub ours: LineRange,
    pub theirs: LineRange,
    pub ours_diffs: Vec<LineRangeMapping>,
    pub theirs_diffs: Vec<LineRangeMapping>,
}

impl Range {
    /// Both sides change it: someone has to choose.
    pub fn is_conflicting(&self) -> bool {
        !self.ours_diffs.is_empty() && !self.theirs_diffs.is_empty()
    }
    pub fn range(&self, input: Input) -> LineRange {
        match input {
            Input::Ours => self.ours,
            Input::Theirs => self.theirs,
        }
    }
    pub fn diffs(&self, input: Input) -> &[LineRangeMapping] {
        match input {
            Input::Ours => &self.ours_diffs,
            Input::Theirs => &self.theirs_diffs,
        }
    }
}

/// The three versions of a file and the ranges they differ in.
#[derive(Clone, Debug)]
pub struct Merge {
    pub base: Vec<String>,
    pub ours: Vec<String>,
    pub theirs: Vec<String>,
    pub ranges: Vec<Range>,
    /// One side deleted the file and the other changed it: the choice is the whole file
    /// (keep it with the other side's changes, or delete it), not range by range.
    pub deleted: Option<Input>,
}

fn merge_diff(base: &[String], other: &[String]) -> Vec<LineRangeMapping> {
    vscode_diff::compute_diff(
        base,
        other,
        DiffOptions {
            algorithm: DiffAlgorithm::Advanced,
            max_computation_time_ms: 2000,
            ..Default::default()
        },
    )
    .changes
}

/// A file's lines, without line endings (a last empty line stays: the file ends with a newline).
pub fn lines_of(text: &str) -> Vec<String> {
    text.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect()
}

impl Merge {
    pub fn new(base: Vec<String>, ours: Vec<String>, theirs: Vec<String>) -> Self {
        let d1 = merge_diff(&base, &ours);
        let d2 = merge_diff(&base, &theirs);
        let ranges = align(&d1, &d2)
            .into_iter()
            .map(|a| Range {
                base: a.input,
                ours: a.output1,
                theirs: a.output2,
                ours_diffs: a.mappings1,
                theirs_diffs: a.mappings2,
            })
            .collect();
        Merge {
            base,
            ours,
            theirs,
            ranges,
            deleted: None,
        }
    }

    /// The three versions of a file in conflict, from git's index (stages 1, 2 and 3). A side
    /// that deleted the file is noted in `deleted` (its lines are empty); a file that isn't
    /// UTF-8 text can't be merged here (it would come back with its letters replaced).
    pub fn of_conflict(repo: &Path, path: &str) -> Result<Self> {
        let stage = |n: u8| -> Result<Option<Vec<String>>> {
            let out = crate::gitview::command(repo, None)
                .args(["show", &format!(":{n}:{path}")])
                .output()
                .context("running git")?;
            if !out.status.success() {
                return Ok(None);
            }
            match String::from_utf8(out.stdout) {
                Ok(t) => Ok(Some(lines_of(&t))),
                Err(_) => bail!(
                    "{path} isn't UTF-8 text: it can't be merged here without changing it (use Simple, or Open in editor)"
                ),
            }
        };
        let (base, ours, theirs) = (stage(1)?, stage(2)?, stage(3)?);
        // no side in the index: the file isn't in conflict (settled already, or a wrong path);
        // merging nothing would empty it
        if ours.is_none() && theirs.is_none() {
            bail!("{path} isn't in conflict");
        }
        let deleted = match (&ours, &theirs) {
            (None, Some(_)) => Some(Input::Ours),
            (Some(_), None) => Some(Input::Theirs),
            _ => None,
        };
        let empty = || vec![String::new()];
        let mut m = Merge::new(
            base.unwrap_or_else(empty),
            ours.unwrap_or_else(empty),
            theirs.unwrap_or_else(empty),
        );
        m.deleted = deleted;
        Ok(m)
    }

    pub fn lines(&self, input: Input) -> &[String] {
        match input {
            Input::Ours => &self.ours,
            Input::Theirs => &self.theirs,
        }
    }

    /// What to start from: a range only one side changes takes that side (git does the same);
    /// a range both change waits for a choice (`Base` until then).
    pub fn initial_states(&self) -> Vec<State> {
        self.ranges
            .iter()
            .map(
                |r| match (r.ours_diffs.is_empty(), r.theirs_diffs.is_empty()) {
                    (false, true) => State::Ours,
                    (true, false) => State::Theirs,
                    _ => State::Base,
                },
            )
            .collect()
    }

    /// The edit of the base a state gives for a range, and the state it really gives (taking
    /// both can fall back to one side's lines when their changes overlap).
    pub fn edit_for(&self, index: usize, state: State) -> (Option<LineEdit>, State) {
        let range = &self.ranges[index];
        let mut included = Vec::new();
        for input in [Input::Ours, Input::Theirs] {
            if state.includes(input) {
                if let Some(combined) = join(range.diffs(input)) {
                    included.push((combined, input));
                }
            }
        }
        match &included[..] {
            [] => (None, State::Base),
            [(combined, input)] => (
                Some(line_edit(combined, self.lines(*input))),
                State::Base.with_input(*input, true),
            ),
            _ => {
                let State::Both { first, smart } = state else {
                    unreachable!("only both takes both sides")
                };
                let combined = if smart {
                    self.smart_combine(index, first)
                } else {
                    Some(self.dumb_combine(index, first))
                };
                match combined {
                    Some(edit) => (Some(edit), state),
                    None => (
                        Some(self.dumb_combine(index, first)),
                        State::Both {
                            first,
                            smart: false,
                        },
                    ),
                }
            }
        }
    }

    /// Both sides' changed characters can be merged into one (they don't overlap).
    pub fn can_be_combined(&self, index: usize) -> bool {
        self.smart_combine(index, Input::Ours).is_some()
    }

    /// Both sides' character changes applied to the base, `first`'s first where they start at
    /// the same place; `None` when they overlap.
    fn smart_combine(&self, index: usize, first: Input) -> Option<LineEdit> {
        let range = &self.ranges[index];
        let mut changes = Vec::new();
        for input in [Input::Ours, Input::Theirs] {
            for diff in range.diffs(input) {
                for inner in inner_changes(diff) {
                    changes.push((inner, input));
                }
            }
        }
        changes.sort_by_key(|(inner, input)| {
            let (s, e) = (inner.original.start, inner.original.end);
            (s.line, s.column, e.line, e.column, *input != first)
        });
        let edits: Vec<(vscode_diff::Range, String)> = changes
            .into_iter()
            .map(|(inner, input)| {
                (
                    inner.original,
                    text_in_range(self.lines(input), inner.modified.start, inner.modified.end),
                )
            })
            .collect();
        edits_to_line_edit(range.base, &edits, &self.base)
    }

    /// `first`'s lines, then the other side's.
    fn dumb_combine(&self, index: usize, first: Input) -> LineEdit {
        let range = &self.ranges[index];
        let mut lines = range_lines(self.lines(first), range.range(first)).to_vec();
        lines.extend_from_slice(range_lines(
            self.lines(first.other()),
            range.range(first.other()),
        ));
        LineEdit {
            range: range.base,
            lines,
        }
    }

    /// A range's lines on one side.
    pub fn side_lines(&self, index: usize, input: Input) -> &[String] {
        range_lines(self.lines(input), self.ranges[index].range(input))
    }

    /// The base's lines between two ranges (or before the first, after the last): `from` and
    /// `to` are 1-based base lines, `to` not included.
    pub fn base_between(&self, from: usize, to: usize) -> &[String] {
        range_lines(&self.base, LineRange::new(from, to.max(from)))
    }

    /// The lines a range gives with a state (the base's own lines when it takes neither side).
    pub fn lines_for(&self, index: usize, state: State) -> Vec<String> {
        match self.edit_for(index, state).0 {
            Some(e) => e.lines,
            None => range_lines(&self.base, self.ranges[index].base).to_vec(),
        }
    }

    /// The merged file: the base with each range's lines as its state gives them.
    pub fn result(&self, states: &[State]) -> Vec<String> {
        let mut out = Vec::with_capacity(self.base.len());
        let mut at = 1; // the next base line to copy (1-based)
        for (i, r) in self.ranges.iter().enumerate() {
            out.extend_from_slice(range_lines(&self.base, LineRange::new(at, r.base.start)));
            out.extend(self.lines_for(i, states.get(i).copied().unwrap_or(State::Base)));
            at = r.base.end;
        }
        out.extend_from_slice(range_lines(
            &self.base,
            LineRange::new(at, self.base.len() + 1),
        ));
        out
    }
}

fn line_edit(mapping: &LineRangeMapping, output: &[String]) -> LineEdit {
    LineEdit {
        range: mapping.original,
        lines: range_lines(output, mapping.modified).to_vec(),
    }
}

fn range_lines(lines: &[String], range: LineRange) -> &[String] {
    let from = (range.start.max(1) - 1).min(lines.len());
    let to = (range.end.max(1) - 1).min(lines.len()).max(from);
    &lines[from..to]
}

/// Every mapping joined into one (it has no character changes).
fn join(mappings: &[LineRangeMapping]) -> Option<LineRangeMapping> {
    let (first, rest) = mappings.split_first()?;
    let mut joined = LineRangeMapping::new(first.original, first.modified);
    for m in rest {
        joined = LineRangeMapping::new(
            joined.original.join(&m.original),
            joined.modified.join(&m.modified),
        );
    }
    Some(joined)
}

/// The character changes, else the whole lines as one.
fn inner_changes(mapping: &LineRangeMapping) -> Vec<vscode_diff::RangeMapping> {
    match &mapping.inner_changes {
        Some(changes) => changes.clone(),
        None => vec![vscode_diff::RangeMapping {
            original: vscode_diff::Range::new(mapping.original.start, 1, mapping.original.end, 1),
            modified: vscode_diff::Range::new(mapping.modified.start, 1, mapping.modified.end, 1),
        }],
    }
}

struct Alignment {
    input: LineRange,
    output1: LineRange,
    mappings1: Vec<LineRangeMapping>,
    output2: LineRange,
    mappings2: Vec<LineRangeMapping>,
}

/// Both sides' mappings grouped where their base ranges touch (`MappingAlignment.compute`).
fn align(diffs1: &[LineRangeMapping], diffs2: &[LineRangeMapping]) -> Vec<Alignment> {
    let mut combined: Vec<(usize, &LineRangeMapping)> = diffs1
        .iter()
        .map(|d| (0, d))
        .chain(diffs2.iter().map(|d| (1, d)))
        .collect();
    combined.sort_by_key(|(_, d)| d.original.start);
    let mut current: [Vec<LineRangeMapping>; 2] = [Vec::new(), Vec::new()];
    let mut delta = [0isize; 2];
    let mut current_input: Option<LineRange> = None;
    let mut alignments = Vec::new();
    let push = |input: LineRange,
                current: &mut [Vec<LineRangeMapping>; 2],
                delta: [isize; 2],
                alignments: &mut Vec<Alignment>| {
        let output = |side: usize| match join(&current[side]) {
            Some(m) => extend_input_range(&m, input),
            None => LineRange::new(
                input.start.saturating_add_signed(delta[side]),
                input.end.saturating_add_signed(delta[side]),
            ),
        };
        let (output1, output2) = (output(0), output(1));
        alignments.push(Alignment {
            input,
            output1,
            mappings1: std::mem::take(&mut current[0]),
            output2,
            mappings2: std::mem::take(&mut current[1]),
        });
    };
    for (side, diff) in combined {
        if let Some(input) = current_input.filter(|i| !i.intersects_or_touches(&diff.original)) {
            push(input, &mut current, delta, &mut alignments);
            current_input = None;
        }
        delta[side] = diff.modified.end as isize - diff.original.end as isize;
        current_input = Some(current_input.map_or(diff.original, |i| i.join(&diff.original)));
        current[side].push(diff.clone());
    }
    if let Some(input) = current_input {
        push(input, &mut current, delta, &mut alignments);
    }
    alignments
}

fn extend_input_range(mapping: &LineRangeMapping, extended: LineRange) -> LineRange {
    let start_delta = mapping.original.start - extended.start;
    let end_delta = extended.end - mapping.original.end;
    LineRange::new(
        mapping.modified.start - start_delta,
        mapping.modified.end + end_delta,
    )
}

/// Character edits of the base turned into a line edit of `range`; `None` when they overlap or
/// change the line breaks around it.
fn edits_to_line_edit(
    range: LineRange,
    edits: &[(vscode_diff::Range, String)],
    base: &[String],
) -> Option<LineEdit> {
    let starts_line_before = range.start > 1;
    let mut current = if starts_line_before {
        vscode_diff::Position {
            line: range.start - 1,
            column: max_column(base, range.start - 1),
        }
    } else {
        vscode_diff::Position {
            line: range.start,
            column: 1,
        }
    };
    let mut text = String::new();
    for (edit_range, new_text) in edits {
        let start = edit_range.start;
        if (current.line, current.column) > (start.line, start.column) {
            return None;
        }
        text.push_str(&text_in_range(base, current, start));
        if start.line > base.len() {
            text.push('\n');
        }
        text.push_str(new_text);
        current = edit_range.end;
    }
    let ends_line_after = range.end <= base.len();
    let end = if ends_line_after {
        vscode_diff::Position {
            line: range.end,
            column: 1,
        }
    } else {
        vscode_diff::Position {
            line: range.end - 1,
            column: usize::MAX,
        }
    };
    text.push_str(&text_in_range(base, current, end));
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    if starts_line_before {
        if !lines[0].is_empty() {
            return None;
        }
        lines.remove(0);
    }
    if ends_line_after {
        if lines.last().is_some_and(|l| !l.is_empty()) {
            return None;
        }
        lines.pop();
    }
    Some(LineEdit { range, lines })
}

fn max_column(lines: &[String], line: usize) -> usize {
    lines
        .get(line.max(1) - 1)
        .map_or(1, |l| l.chars().count() + 1)
}

fn validate(lines: &[String], p: vscode_diff::Position) -> (usize, usize) {
    if lines.is_empty() {
        return (1, 1);
    }
    if p.line > lines.len() {
        return (lines.len(), max_column(lines, lines.len()));
    }
    let line = p.line.max(1);
    (line, p.column.clamp(1, max_column(lines, line)))
}

/// The text between two positions (1-based), with "\n" line breaks; columns count characters.
fn text_in_range(
    lines: &[String],
    start: vscode_diff::Position,
    end: vscode_diff::Position,
) -> String {
    let (start, end) = (validate(lines, start), validate(lines, end));
    if start >= end {
        return String::new();
    }
    let mut text = String::new();
    for line in start.0..=end.0 {
        let chars = lines[line - 1].chars();
        let from = if line == start.0 { start.1 - 1 } else { 0 };
        if line == end.0 {
            text.extend(chars.skip(from).take(end.1 - 1 - from));
        } else {
            text.extend(chars.skip(from));
            text.push('\n');
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(s: &str) -> Vec<String> {
        lines_of(s)
    }

    #[test]
    fn takes_one_side_or_both() {
        let base = l("fn main() {\n    println!(\"hello\");\n}\n\nfn other() {}\n");
        let ours = l("fn main() {\n    println!(\"hello from main\");\n}\n\nfn other() {}\n");
        let theirs =
            l("fn main() {\n    println!(\"hello from feature\");\n}\n\nfn other() { run(); }\n");
        let m = Merge::new(base, ours.clone(), theirs.clone());
        assert_eq!(m.ranges.len(), 2);
        // the println line: both changed it
        assert!(m.ranges[0].is_conflicting());
        // other(): only theirs
        assert!(!m.ranges[1].is_conflicting());
        let init = m.initial_states();
        assert_eq!(init, vec![State::Base, State::Theirs]);
        // ours for the conflict, theirs for the rest
        let r = m.result(&[State::Ours, State::Theirs]);
        assert_eq!(r[1], "    println!(\"hello from main\");");
        assert_eq!(r[4], "fn other() { run(); }");
        // both, ours first: their inserted words merged in one line (as VS Code does)...
        let smart = State::Both {
            first: Input::Ours,
            smart: true,
        };
        let r = m.result(&[smart, State::Theirs]);
        assert_eq!(r[1], "    println!(\"hello from main from feature\");");
        // ...or, not smart, ours' line then theirs'
        let plain = State::Both {
            first: Input::Ours,
            smart: false,
        };
        let r = m.result(&[plain, State::Theirs]);
        assert_eq!(
            &r[1..3],
            &[
                "    println!(\"hello from main\");".to_string(),
                "    println!(\"hello from feature\");".to_string()
            ]
        );
        // neither: the base's line
        let r = m.result(&[State::Base, State::Base]);
        assert_eq!(r[1], "    println!(\"hello\");");
        assert_eq!(r.len(), m.base.len());
    }

    #[test]
    fn combines_changes_that_dont_overlap() {
        let base = l("let a = 1; let b = 2;\n");
        let ours = l("let a = 10; let b = 2;\n");
        let theirs = l("let a = 1; let b = 20;\n");
        let m = Merge::new(base, ours, theirs);
        assert_eq!(m.ranges.len(), 1);
        assert!(m.can_be_combined(0));
        let r = m.result(&[State::Both {
            first: Input::Ours,
            smart: true,
        }]);
        assert_eq!(r[0], "let a = 10; let b = 20;");
    }

    #[test]
    fn toggles_like_vscode() {
        let s = State::Base.toggle(Input::Ours);
        assert_eq!(s, State::Ours);
        let s = s.toggle(Input::Theirs);
        assert_eq!(
            s,
            State::Both {
                first: Input::Ours,
                smart: true
            }
        );
        assert_eq!(s.toggle(Input::Ours), State::Theirs);
        assert_eq!(State::Theirs.toggle(Input::Theirs), State::Base);
    }

    #[test]
    fn knows_a_deleted_side_and_refuses_non_utf8() {
        let d = std::env::temp_dir().join(format!("agentdeck-m3del-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let g = |a: &[&str]| {
            let o = crate::gitview::command(&d, None).args(a).output().unwrap();
            String::from_utf8_lossy(&o.stdout).to_string()
        };
        g(&["init", "-q", "-b", "main"]);
        g(&["config", "user.name", "T"]);
        g(&["config", "user.email", "t@example.com"]);
        std::fs::write(d.join("old.rs"), "fn a() {}\n").unwrap();
        std::fs::write(d.join("latin.txt"), b"caf\xe9\n").unwrap();
        g(&["add", "."]);
        g(&["commit", "-qm", "base"]);
        g(&["checkout", "-qb", "other"]);
        g(&["rm", "-q", "old.rs"]);
        std::fs::write(d.join("latin.txt"), b"caf\xe9 au lait\n").unwrap();
        g(&["commit", "-qam", "other"]);
        g(&["checkout", "-q", "main"]);
        std::fs::write(d.join("old.rs"), "fn a() { b(); }\n").unwrap();
        std::fs::write(d.join("latin.txt"), b"caf\xe9 noir\n").unwrap();
        g(&["commit", "-qam", "main"]);
        g(&["merge", "other"]);
        let m = Merge::of_conflict(&d, "old.rs").unwrap();
        assert_eq!(m.deleted, Some(Input::Theirs));
        assert_eq!(m.ours[0], "fn a() { b(); }");
        let e = Merge::of_conflict(&d, "latin.txt").unwrap_err().to_string();
        assert!(e.contains("isn't UTF-8"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
