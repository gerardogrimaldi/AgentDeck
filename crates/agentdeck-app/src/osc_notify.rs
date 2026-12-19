//! Notifications a program asks the terminal for: OSC 9 (`ESC ] 9 ; message BEL`, iTerm2 /
//! Windows Terminal style) and OSC 777 (`ESC ] 777 ; notify ; title ; body BEL`, rxvt style).
//! alacritty_terminal ignores both, so the raw output is scanned before it is drawn.
//! OSC 9 with a number first (`9;4;…` progress, ConEmu's other `9;n` codes) is not a message.
//! Also the program's own status, OSC 7501 (`ESC ] 7501 ; state=blocked:app=x ESC \`, the
//! open "program status protocol" herdr uses): working, blocked (needs you), done or idle.

/// Longest OSC kept while waiting for its end (anything longer is not a notification).
const MAX: usize = 4096;

#[derive(Default)]
pub struct Scanner {
    /// Inside an OSC: the bytes after `ESC ]` so far.
    osc: Option<Vec<u8>>,
    /// The previous byte was ESC.
    esc: bool,
    /// The last status the program reported (OSC 7501), not yet taken.
    state: Option<State>,
}

/// A program's own status (OSC 7501).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Working,
    Blocked,
    Done,
    Idle,
}

/// What a program asked to show: (title, body). Title may be empty.
pub type Note = (String, String);

impl Scanner {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Note> {
        let mut out = Vec::new();
        for &b in bytes {
            match &mut self.osc {
                None => {
                    if self.esc && b == b']' {
                        self.osc = Some(Vec::new());
                    }
                    self.esc = b == 0x1b;
                }
                Some(buf) => {
                    // ends with BEL, or ST (ESC \)
                    let end = b == 0x07 || (self.esc && b == b'\\');
                    if end {
                        if self.esc {
                            buf.pop(); // the ESC of ESC \
                        }
                        if let Some(n) = parse(buf) {
                            out.push(n);
                        } else if let Some(st) = parse_state(buf) {
                            self.state = Some(st);
                        }
                        self.osc = None;
                        self.esc = false;
                        continue;
                    }
                    self.esc = b == 0x1b;
                    buf.push(b);
                    if buf.len() > MAX || b == 0x18 || b == 0x1a {
                        self.osc = None; // too long, or cancelled (CAN / SUB)
                    }
                }
            }
        }
        out
    }
}

impl Scanner {
    /// The status the program reported last since the previous call, if any.
    pub fn take_state(&mut self) -> Option<State> {
        self.state.take()
    }
}

fn parse_state(osc: &[u8]) -> Option<State> {
    let s = String::from_utf8_lossy(osc);
    let rest = s.strip_prefix("7501;")?;
    let v = rest
        .split([';', ':'])
        .find_map(|kv| kv.trim().strip_prefix("state="))?;
    Some(match v.trim().to_ascii_lowercase().as_str() {
        "working" | "busy" | "running" => State::Working,
        "blocked" | "needs_you" | "needs-you" | "waiting" | "input" => State::Blocked,
        "done" | "finished" => State::Done,
        "idle" => State::Idle,
        _ => return None,
    })
}

fn parse(osc: &[u8]) -> Option<Note> {
    let s = String::from_utf8_lossy(osc);
    let clean = |t: &str| {
        t.chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .trim()
            .to_string()
    };
    if let Some(msg) = s.strip_prefix("9;") {
        // ConEmu's numbered codes (progress etc.) are not messages
        let first = msg.split(';').next().unwrap_or("");
        let numbered = !first.is_empty() && first.chars().all(|c| c.is_ascii_digit());
        if numbered || msg.trim().is_empty() {
            return None;
        }
        return Some((String::new(), clean(msg)));
    }
    if let Some(rest) = s.strip_prefix("777;notify;") {
        let (title, body) = rest.split_once(';').unwrap_or((rest, ""));
        let (title, body) = (clean(title), clean(body));
        if title.is_empty() && body.is_empty() {
            return None;
        }
        return Some((title, body));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_status() {
        let mut s = Scanner::default();
        assert!(s
            .feed(b"x\x1b]7501;state=blocked:app=my-agent\x1b\\y")
            .is_empty());
        assert_eq!(s.take_state(), Some(State::Blocked));
        assert_eq!(s.take_state(), None);
        s.feed(b"\x1b]7501;app=a;state=working\x07");
        assert_eq!(s.take_state(), Some(State::Working));
        s.feed(b"\x1b]7501;state=nonsense\x07");
        assert_eq!(s.take_state(), None);
    }

    #[test]
    fn finds_messages() {
        let mut s = Scanner::default();
        let n = s.feed(
            b"hi \x1b]9;Claude needs your input\x07 and \x1b]777;notify;Build;done in 3s\x1b\\.",
        );
        assert_eq!(
            n,
            vec![
                (String::new(), "Claude needs your input".to_string()),
                ("Build".to_string(), "done in 3s".to_string())
            ]
        );
    }

    #[test]
    fn split_across_reads() {
        let mut s = Scanner::default();
        assert!(s.feed(b"\x1b]9;Wai").is_empty());
        assert!(s.feed(b"ting for").is_empty());
        assert_eq!(s.feed(b" you\x1b").len(), 0);
        assert_eq!(
            s.feed(b"\\"),
            vec![(String::new(), "Waiting for you".to_string())]
        );
    }

    #[test]
    fn ignores_other_codes() {
        let mut s = Scanner::default();
        // progress, a title change, a hyperlink, and a bare 9
        let n = s.feed(b"\x1b]9;4;1;50\x07\x1b]0;my title\x07\x1b]8;;http://x\x07\x1b]9;12\x07");
        assert!(n.is_empty(), "{n:?}");
    }
}
