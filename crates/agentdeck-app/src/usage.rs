//! Tokens, context and cost of a Claude Code session, added up from its session file (each
//! reply there carries its model and token counts). Prices are Anthropic's list prices per
//! million tokens, so the cost is an estimate; a model not in the table (a local one through
//! Ollama) has tokens but no cost.

use std::collections::HashMap;

/// One reply's counts.
#[derive(Clone, Debug, Default, PartialEq)]
struct Reply {
    model: String,
    input: u64,
    cache_write_5m: u64,
    cache_write_1h: u64,
    cache_read: u64,
    output: u64,
    fast: bool,
    /// "2026-12-19T04:20:00.000Z"
    at: String,
}

impl Reply {
    fn prompt(&self) -> u64 {
        self.input + self.cache_write_5m + self.cache_write_1h + self.cache_read
    }
    fn cost(&self) -> Option<f64> {
        let p = price(&self.model, self.prompt())?;
        let f = if self.fast { p.fast } else { 1.0 };
        let m = 1e-6 * f;
        Some(
            m * (self.input as f64 * p.input
                + self.cache_write_5m as f64 * p.write_5m
                + self.cache_write_1h as f64 * p.write_1h
                + self.cache_read as f64 * p.read
                + self.output as f64 * p.output),
        )
    }
}

/// The running total of one session.
#[derive(Clone, Debug, Default)]
pub struct Tally {
    /// Replies by message id (a reply can be written over several lines: the last wins).
    replies: HashMap<String, Reply>,
    /// The latest reply's id.
    last: Option<String>,
    /// Changes with every line taken in, and the summary made for it and for which day: the
    /// bottom bar asks every frame, and adding up every reply each time is wasted work.
    rev: u64,
    cached: Option<(u64, String, Summary)>,
}

/// What the bar shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    /// "Opus 5.5"
    pub model: String,
    pub tokens: u64,
    /// Share of the prompt tokens read from the cache (0..1).
    pub cached: f32,
    /// Tokens the latest reply was given (what the model has in mind now), and the window.
    pub context: u64,
    pub window: u64,
    /// None: a model without a list price here (a local one, or Codex).
    pub cost: Option<f64>,
    /// Cost and tokens of replies made today.
    pub today: f64,
    pub today_tokens: u64,
    /// A local model: tokens are free.
    pub local: bool,
    /// Plan use the agent reports: the 5-hour window and the week.
    pub plan: Vec<Limit>,
}

/// One limit of the plan, as the agent reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    /// "5h", "week"
    pub span: String,
    /// 0..100
    pub used: f32,
    /// When it starts over (Unix seconds), if known.
    pub resets: Option<u64>,
}

impl Limit {
    /// Its window ended: what it said is no longer true.
    pub fn stale(&self, now: u64) -> bool {
        self.resets.is_some_and(|r| r <= now)
    }
}

/// Seconds since 1970 now.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// "2h 10m", "3d 4h", "12m": the time until `at`.
pub fn until(at: u64, now: u64) -> String {
    let s = at.saturating_sub(now);
    let (d, h, m) = (s / 86_400, s % 86_400 / 3_600, s % 3_600 / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{}m", m.max(1))
    }
}

/// The limits in what Claude Code hands a status line: `{"five_hour": {"used_percentage":
/// 23.5, "resets_at": 1738425600}, "seven_day": {…}}`. Either may be missing.
pub fn claude_limits(rate_limits: &serde_json::Value) -> Vec<Limit> {
    [("five_hour", "5h"), ("seven_day", "week")]
        .iter()
        .filter_map(|(k, span)| {
            let l = &rate_limits[*k];
            Some(Limit {
                span: (*span).into(),
                used: l["used_percentage"].as_f64()? as f32,
                resets: l["resets_at"].as_u64(),
            })
        })
        .collect()
}

impl Tally {
    /// Take one line of the session file (anything but a reply is skipped).
    /// `summary`, made again only after new lines or on a new day.
    pub fn summary_cached(&mut self, today: &str) -> Summary {
        if let Some((rev, day, s)) = &self.cached {
            if *rev == self.rev && day == today {
                return s.clone();
            }
        }
        let s = self.summary(today);
        self.cached = Some((self.rev, today.to_string(), s.clone()));
        s
    }

    pub fn feed(&mut self, line: &[u8]) {
        self.rev += 1;
        // cheap test first: most lines are not replies
        if !contains(line, b"\"usage\"") || !contains(line, b"\"assistant\"") {
            return;
        }
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else {
            return;
        };
        if v["type"] != "assistant" {
            return;
        }
        let m = &v["message"];
        let u = &m["usage"];
        if !u.is_object() {
            return;
        }
        let n = |k: &str| u[k].as_u64().unwrap_or(0);
        let write_1h = u["cache_creation"]["ephemeral_1h_input_tokens"]
            .as_u64()
            .unwrap_or(0);
        let write_all = n("cache_creation_input_tokens");
        let r = Reply {
            model: m["model"].as_str().unwrap_or_default().to_string(),
            input: n("input_tokens"),
            cache_write_1h: write_1h.min(write_all),
            cache_write_5m: write_all.saturating_sub(write_1h),
            cache_read: n("cache_read_input_tokens"),
            output: n("output_tokens"),
            fast: u["speed"] == "fast",
            at: v["timestamp"].as_str().unwrap_or_default().to_string(),
        };
        // Claude Code's own bookkeeping lines carry a synthetic model and no tokens
        if r.model.is_empty() || r.model.starts_with('<') {
            return;
        }
        let id = m["id"]
            .as_str()
            .or(v["requestId"].as_str())
            .or(v["uuid"].as_str())
            .unwrap_or_default()
            .to_string();
        self.last = Some(id.clone());
        self.replies.insert(id, r);
    }

    pub fn is_empty(&self) -> bool {
        self.replies.is_empty()
    }

    /// The totals, with `today` ("YYYY-MM-DD", UTC) for the day's cost.
    pub fn summary(&self, today: &str) -> Summary {
        let mut s = Summary::default();
        let (mut prompt, mut read) = (0u64, 0u64);
        let mut cost = Some(0.0);
        for r in self.replies.values() {
            // tokens as Codex counts them too: without cache reads (the context sent again with
            // every request), so the panes' totals add up to one measure; the cost still has them
            let fresh = r.prompt().saturating_sub(r.cache_read) + r.output;
            s.tokens += fresh;
            prompt += r.prompt();
            read += r.cache_read;
            match (cost, r.cost()) {
                (Some(c), Some(x)) => cost = Some(c + x),
                _ => cost = None,
            }
            if r.at.starts_with(today) {
                s.today += r.cost().unwrap_or(0.0);
                s.today_tokens += fresh;
            }
        }
        s.cached = if prompt > 0 {
            read as f32 / prompt as f32
        } else {
            0.0
        };
        s.cost = cost;
        s.local = cost.is_none();
        if let Some(l) = self.last.as_ref().and_then(|id| self.replies.get(id)) {
            s.model = short_model(&l.model);
            s.context = l.prompt() + l.output;
            s.window = window(&l.model, s.context);
        }
        s
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Prices in USD per million tokens, and the fast-mode multiplier.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Price {
    input: f64,
    write_5m: f64,
    write_1h: f64,
    read: f64,
    output: f64,
    fast: f64,
}

const fn p(input: f64, write_5m: f64, write_1h: f64, read: f64, output: f64, fast: f64) -> Price {
    Price {
        input,
        write_5m,
        write_1h,
        read,
        output,
        fast,
    }
}

/// List price of a model id ("claude-opus-5-5", "claude-sonnet-4-6-20260101"…). `prompt`:
/// the reply's prompt tokens (Haiku 5.5 costs more past 100k).
fn price(model: &str, prompt: u64) -> Option<Price> {
    let m = model.to_ascii_lowercase();
    let has = |k: &str| m.contains(k);
    Some(if has("fable-5-2") || has("mythos-5-2") {
        p(8.0, 10.0, 16.0, 0.20, 40.0, 2.0)
    } else if has("fable-5-1") || has("mythos-5-1") {
        p(10.0, 12.5, 20.0, 0.25, 50.0, 1.0)
    } else if has("fable-5") || has("mythos-5") {
        p(10.0, 12.5, 20.0, 1.0, 50.0, 1.0)
    } else if has("opus-5-5") {
        p(4.0, 5.0, 8.0, 0.20, 20.0, 2.0)
    } else if has("opus-5")
        || has("opus-4-8")
        || has("opus-4-7")
        || has("opus-4-6")
        || has("opus-4-5")
    {
        p(5.0, 6.25, 10.0, 0.50, 25.0, 2.0)
    } else if has("opus-4") {
        p(15.0, 18.75, 30.0, 1.50, 75.0, 1.0)
    } else if has("sonnet-5-5") {
        p(2.0, 2.5, 4.0, 0.10, 10.0, 1.0)
    } else if has("sonnet-5") {
        p(2.0, 2.5, 4.0, 0.20, 10.0, 1.0)
    } else if has("sonnet-4") || has("sonnet-3") {
        p(3.0, 3.75, 6.0, 0.30, 15.0, 1.0)
    } else if has("haiku-5-5") && prompt > 100_000 {
        p(0.50, 0.625, 1.0, 0.05, 2.50, 1.0)
    } else if has("haiku-5-5") {
        p(0.10, 0.125, 0.20, 0.01, 0.50, 1.0)
    } else if has("haiku-4-5") {
        p(1.0, 1.25, 2.0, 0.10, 5.0, 1.0)
    } else {
        return None;
    })
}

/// The context window: 1M tokens for the models that have it at standard price, else 200k
/// (or 1M when a reply already went past 200k).
fn window(model: &str, used: u64) -> u64 {
    let m = model.to_ascii_lowercase();
    let big = [
        "fable",
        "mythos",
        "opus-5",
        "sonnet-5",
        "opus-4-6",
        "opus-4-7",
        "opus-4-8",
        "sonnet-4-6",
    ]
    .iter()
    .any(|k| m.contains(k))
        || m.contains("[1m]");
    if big || used > 200_000 {
        1_000_000
    } else {
        200_000
    }
}

/// "claude-opus-5-5-20261201" → "Opus 5.5"; other names as they are.
pub fn short_model(id: &str) -> String {
    let base = id.split('[').next().unwrap_or(id);
    let Some(rest) = base.strip_prefix("claude-") else {
        return base.to_string();
    };
    let parts: Vec<&str> = rest
        .split('-')
        .filter(|p| !(p.len() == 8 && p.chars().all(|c| c.is_ascii_digit())))
        .collect();
    let Some((name, ver)) = parts.split_first() else {
        return base.to_string();
    };
    let mut c = name.chars();
    let name = match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    };
    if ver.is_empty() {
        name
    } else {
        format!("{name} {}", ver.join("."))
    }
}

/// Today's date in UTC, "YYYY-MM-DD" (session files stamp replies in UTC).
pub fn today_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// "1.25M", "38.4k", "912".
pub fn tokens(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}k", n as f64 / 1e3).replace(".0k", "k"),
        _ => format!("{:.2}M", n as f64 / 1e6),
    }
}

/// "$3.42", "$0.04", "<$0.01".
pub fn dollars(x: f64) -> String {
    if x > 0.0 && x < 0.01 {
        "<$0.01".into()
    } else {
        format!("${x:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_is_made_again_only_after_new_lines() {
        let mut t = Tally::default();
        let a = t.summary_cached("2026-12-24");
        assert_eq!(t.summary_cached("2026-12-24"), a);
        let rev = t.rev;
        t.feed(b"{}");
        assert_ne!(t.rev, rev);
        // a new day makes it again too
        let _ = t.summary_cached("2026-12-25");
        assert_eq!(t.cached.as_ref().map(|c| c.1.as_str()), Some("2026-12-25"));
    }

    #[test]
    fn claude_plan_limits() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"five_hour":{"used_percentage":23.5,"resets_at":1000},"seven_day":{"used_percentage":41.2}}"#,
        )
        .unwrap();
        let l = claude_limits(&v);
        assert_eq!(l.len(), 2);
        assert_eq!(
            (l[0].span.as_str(), l[0].used, l[0].resets),
            ("5h", 23.5, Some(1000))
        );
        assert_eq!((l[1].span.as_str(), l[1].resets), ("week", None));
        assert!(l[0].stale(1000) && !l[0].stale(999) && !l[1].stale(u64::MAX));
        assert!(claude_limits(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn time_until() {
        assert_eq!(until(100 + 2 * 3600 + 10 * 60, 100), "2h 10m");
        assert_eq!(until(3 * 86_400 + 4 * 3600, 0), "3d 4h");
        assert_eq!(until(12 * 60 + 5, 0), "12m");
        assert_eq!(until(5, 10), "1m");
    }

    const LINE: &str = r#"{"type":"assistant","timestamp":"2026-12-19T04:00:00Z","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":1000,"cache_creation_input_tokens":2000,"cache_read_input_tokens":100000,"output_tokens":500,"cache_creation":{"ephemeral_1h_input_tokens":2000,"ephemeral_5m_input_tokens":0}}}}"#;

    #[test]
    fn adds_up_a_session() {
        let mut t = Tally::default();
        t.feed(LINE.as_bytes());
        t.feed(LINE.as_bytes()); // the same reply written twice counts once
        t.feed(br#"{"type":"user","message":{"content":"hi"}}"#);
        let s = t.summary("2026-12-19");
        assert_eq!(s.model, "Opus 5.5");
        // 100000 of the prompt came from the cache: 3500 fresh tokens
        assert_eq!(s.tokens, 3_500);
        assert_eq!(s.context, 103_500);
        assert_eq!(s.window, 1_000_000);
        // 1000*4 + 2000*8 + 100000*0.2 + 500*20 = 50000 per million
        let c = s.cost.unwrap();
        assert!((c - 0.05).abs() < 1e-9, "{c}");
        assert!((s.today - 0.05).abs() < 1e-9);
        assert_eq!(s.today_tokens, 3_500);
        assert!(!s.local);
        assert_eq!(t.summary("2026-12-20").today, 0.0);
    }

    #[test]
    fn local_models_have_no_price() {
        let mut t = Tally::default();
        t.feed(LINE.replace("claude-opus-5-5", "qwen3:8b").as_bytes());
        assert_eq!(t.summary("x").cost, None);
        assert!(t.summary("x").local);
        assert_eq!(t.summary("x").model, "qwen3:8b");
    }

    #[test]
    fn names_and_numbers() {
        assert_eq!(short_model("claude-sonnet-4-6-20260101"), "Sonnet 4.6");
        assert_eq!(short_model("claude-fable-5-2[1m]"), "Fable 5.2");
        assert_eq!(tokens(1_250_000), "1.25M");
        assert_eq!(tokens(38_400), "38.4k");
        assert_eq!(tokens(2_000), "2k");
        assert_eq!(dollars(3.4166), "$3.42");
        assert_eq!(today_utc().len(), 10);
    }
}
