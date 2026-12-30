//! Keyboard shortcuts of the window: the actions, their default keys, and the text form of a key
//! combination ("Ctrl+Shift+F"). The window turns these into real keys; this part only knows the
//! words, so the config check and the command line can use it too.

use std::collections::BTreeMap;

/// One thing a shortcut can do.
pub struct ActionInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub default: &'static str,
}

/// Every action, in the order they are listed. `default` is what is used when the config says nothing.
pub const ACTIONS: &[ActionInfo] = &[
    ActionInfo {
        id: "palette",
        label: "Search and run anything",
        default: "Ctrl+K",
    },
    ActionInfo {
        id: "manual",
        label: "Open the manual",
        default: "F1",
    },
    ActionInfo {
        id: "next_tab",
        label: "Next tab",
        default: "Ctrl+Tab",
    },
    ActionInfo {
        id: "prev_tab",
        label: "Previous tab",
        default: "Ctrl+Shift+Tab",
    },
    ActionInfo {
        id: "reopen_tab",
        label: "Reopen the last closed tab",
        default: "Ctrl+Shift+T",
    },
    ActionInfo {
        id: "move_tab_left",
        label: "Move the tab left",
        default: "Ctrl+Shift+PageUp",
    },
    ActionInfo {
        id: "move_tab_right",
        label: "Move the tab right",
        default: "Ctrl+Shift+PageDown",
    },
    ActionInfo {
        id: "next_space",
        label: "Next space",
        default: "Ctrl+Down",
    },
    ActionInfo {
        id: "prev_space",
        label: "Previous space",
        default: "Ctrl+Up",
    },
    // the keys 1 to 9 go with whatever modifiers this has
    ActionInfo {
        id: "jump_space",
        label: "Go to space 1…9 (these keys with 1…9)",
        default: "Ctrl+1",
    },
    ActionInfo {
        id: "last_space",
        label: "Back to the previous space",
        default: "Ctrl+`",
    },
    ActionInfo {
        id: "font_bigger",
        label: "Console text bigger",
        default: "Ctrl+=",
    },
    ActionInfo {
        id: "font_smaller",
        label: "Console text smaller",
        default: "Ctrl+-",
    },
    ActionInfo {
        id: "font_reset",
        label: "Console text back to normal",
        default: "Ctrl+0",
    },
    ActionInfo {
        id: "find",
        label: "Find in the console",
        default: "Ctrl+Shift+F",
    },
    ActionInfo {
        id: "sidebar",
        label: "Show or hide the sidebar",
        default: "Ctrl+B",
    },
    ActionInfo {
        id: "board",
        label: "Show or hide the board",
        default: "Ctrl+Shift+B",
    },
];

/// The keys that can be used, in the words used for them.
pub fn key_names() -> Vec<String> {
    let mut v: Vec<String> = ('A'..='Z').map(|c| c.to_string()).collect();
    v.extend(('0'..='9').map(|c| c.to_string()));
    v.extend((1..=12).map(|n| format!("F{n}")));
    for k in [
        "Tab",
        "Space",
        "Enter",
        "Escape",
        "Backspace",
        "Delete",
        "Insert",
        "Home",
        "End",
        "PageUp",
        "PageDown",
        "Up",
        "Down",
        "Left",
        "Right",
        "`",
        "=",
        "-",
        ",",
        ".",
        "/",
        ";",
        "'",
        "[",
        "]",
        "\\",
    ] {
        v.push(k.to_string());
    }
    v
}

/// A key combination: which of Ctrl, Alt, Shift are held, and the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Combo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// One of [`key_names`].
    pub key: String,
}

impl Combo {
    /// "Ctrl+Alt+Shift+F": always in this order, so the same keys always read the same.
    pub fn text(&self) -> String {
        let mut s = String::new();
        if self.ctrl {
            s.push_str("Ctrl+");
        }
        if self.alt {
            s.push_str("Alt+");
        }
        if self.shift {
            s.push_str("Shift+");
        }
        s.push_str(&self.key);
        s
    }
}

/// Read "ctrl+shift+f", "Ctrl+\`", "F1". None when it is not a key combination that can be used.
/// Without Ctrl or Alt only F1…F12 are allowed: anything else would take a key people type.
pub fn parse(text: &str) -> Option<Combo> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // the key is what comes after the last "+", unless the key is "+" itself (not allowed: use "=")
    let (mods, key) = match text.rfind('+') {
        Some(i) if i + 1 < text.len() => (&text[..i], &text[i + 1..]),
        Some(_) => return None,
        None => ("", text),
    };
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    if !mods.is_empty() {
        for m in mods.split('+') {
            match m.trim().to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                _ => return None,
            }
        }
    }
    let key = key.trim();
    let names = key_names();
    let key = names.iter().find(|n| n.eq_ignore_ascii_case(key))?.clone();
    let f_key =
        key.starts_with('F') && key.len() > 1 && key[1..].chars().all(|c| c.is_ascii_digit());
    if !f_key && !ctrl && !alt {
        return None;
    }
    Some(Combo {
        ctrl,
        alt,
        shift,
        key,
    })
}

/// The key of every action after the config is applied: a listed one, else the default; an empty
/// text turns it off (None), and text that cannot be read falls back to the default.
pub fn effective(config: &BTreeMap<String, String>) -> Vec<(&'static ActionInfo, Option<Combo>)> {
    ACTIONS
        .iter()
        .map(|a| {
            let combo = match config.get(a.id) {
                Some(t) if t.trim().is_empty() => None,
                Some(t) => parse(t).or_else(|| parse(a.default)),
                None => parse(a.default),
            };
            (a, combo)
        })
        .collect()
}

/// What is wrong with the shortcuts in the config: (path, message). Empty = fine.
pub fn problems(config: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut v = Vec::new();
    for (id, text) in config {
        let path = format!("settings.shortcuts.{id}");
        let Some(a) = ACTIONS.iter().find(|a| a.id == id) else {
            v.push((
                path,
                format!(
                    "unknown action (known: {})",
                    ACTIONS.iter().map(|a| a.id).collect::<Vec<_>>().join(", ")
                ),
            ));
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        match parse(text) {
            None => v.push((path, format!("'{text}' is not a key combination (like Ctrl+Shift+F; a letter or digit needs Ctrl or Alt)"))),
            Some(c) if a.id == "jump_space" && c.key != "1" => {
                v.push((path, "write it with the key 1 (like Ctrl+1): the keys 1…9 all go with those modifiers".into()))
            }
            Some(_) => {}
        }
    }
    // two actions on the same keys
    let eff = effective(config);
    for (i, (a, ca)) in eff.iter().enumerate() {
        let Some(ca) = ca else { continue };
        for (b, cb) in eff.iter().skip(i + 1) {
            let Some(cb) = cb else { continue };
            // the digits of the "go to space" action
            let same = ca == cb
                || (a.id == "jump_space" && is_digit_1_9(cb) && same_mods(ca, cb))
                || (b.id == "jump_space" && is_digit_1_9(ca) && same_mods(ca, cb));
            if same {
                v.push((
                    format!("settings.shortcuts.{}", b.id),
                    format!("{} is also used by \"{}\"", cb.text(), a.label),
                ));
            }
        }
    }
    v
}

fn is_digit_1_9(c: &Combo) -> bool {
    c.key.len() == 1 && ('1'..='9').contains(&c.key.chars().next().unwrap_or(' '))
}

fn same_mods(a: &Combo, b: &Combo) -> bool {
    (a.ctrl, a.alt, a.shift) == (b.ctrl, b.alt, b.shift)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn combinations_are_read_in_any_case_and_written_the_same_way() {
        let c = parse("shift+CTRL+f").unwrap();
        assert_eq!(
            (c.ctrl, c.alt, c.shift, c.key.as_str()),
            (true, false, true, "F")
        );
        assert_eq!(c.text(), "Ctrl+Shift+F");
        assert_eq!(
            parse("Ctrl+Alt+Shift+PageDown").unwrap().text(),
            "Ctrl+Alt+Shift+PageDown"
        );
        assert_eq!(parse("ctrl+`").unwrap().key, "`");
        assert_eq!(parse("Ctrl+=").unwrap().text(), "Ctrl+=");
        assert_eq!(parse("F1").unwrap().text(), "F1");
        assert_eq!(parse(" f12 ").unwrap().text(), "F12");
    }

    #[test]
    fn what_cannot_be_used_is_refused() {
        for bad in [
            "",
            "   ",
            "Ctrl+",
            "Ctrl++",
            "Hyper+K",
            "Ctrl+Banana",
            "K",
            "Shift+K",
            "Tab",
            "Enter",
            "Shift+Tab",
            "1",
        ] {
            assert!(parse(bad).is_none(), "{bad:?}");
        }
        // a letter needs Ctrl or Alt; the F keys do not
        assert!(parse("Alt+K").is_some() && parse("F5").is_some() && parse("Shift+F5").is_some());
    }

    #[test]
    fn every_default_is_valid_unique_and_conflict_free() {
        for a in ACTIONS {
            assert!(parse(a.default).is_some(), "{}", a.id);
        }
        let mut ids: Vec<_> = ACTIONS.iter().map(|a| a.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ACTIONS.len(), "ids are unique");
        assert!(
            problems(&BTreeMap::new()).is_empty(),
            "{:?}",
            problems(&BTreeMap::new())
        );
    }

    #[test]
    fn the_config_changes_only_what_it_lists() {
        let c = map(&[("next_tab", "Ctrl+J"), ("manual", ""), ("find", "garbage")]);
        let eff = effective(&c);
        let get = |id: &str| eff.iter().find(|(a, _)| a.id == id).unwrap().1.clone();
        assert_eq!(get("next_tab").unwrap().text(), "Ctrl+J");
        assert_eq!(get("manual"), None, "empty turns it off");
        assert_eq!(
            get("find").unwrap().text(),
            "Ctrl+Shift+F",
            "unreadable: the default stays"
        );
        assert_eq!(get("prev_tab").unwrap().text(), "Ctrl+Shift+Tab");
    }

    #[test]
    fn mistakes_in_the_config_are_found() {
        assert!(problems(&map(&[("fly", "Ctrl+F")]))
            .iter()
            .any(|(p, _)| p.ends_with("fly")));
        assert!(problems(&map(&[("palette", "banana")]))
            .iter()
            .any(|(p, _)| p.ends_with("palette")));
        // two on the same keys, including against a default left alone
        let p = problems(&map(&[("palette", "Ctrl+Tab")]));
        assert!(p.iter().any(|(_, m)| m.contains("also used")), "{p:?}");
        // turning the other one off makes it free
        assert!(problems(&map(&[("palette", "Ctrl+Tab"), ("next_tab", "")])).is_empty());
        // the digits of "go to space"
        assert!(problems(&map(&[("jump_space", "Ctrl+2")]))
            .iter()
            .any(|(p, _)| p.ends_with("jump_space")));
        assert!(problems(&map(&[("jump_space", "Alt+1")])).is_empty());
        assert!(
            !problems(&map(&[("palette", "Ctrl+3")])).is_empty(),
            "Ctrl+3 is one of the digits of go-to-space"
        );
    }
}
