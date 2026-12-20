//! The window's keyboard shortcuts: which keys each action has (the defaults, and what the config
//! changes) and asking whether one was pressed. The words and the rules are in
//! `agentdeck_core::shortcuts`; this part turns them into real keys.

use agentdeck_core::shortcuts as core;
use eframe::egui::{self, Key, Modifiers};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// The names used in the config and the keys they are.
const KEYS: &[(&str, Key)] = &[
    ("A", Key::A),
    ("B", Key::B),
    ("C", Key::C),
    ("D", Key::D),
    ("E", Key::E),
    ("F", Key::F),
    ("G", Key::G),
    ("H", Key::H),
    ("I", Key::I),
    ("J", Key::J),
    ("K", Key::K),
    ("L", Key::L),
    ("M", Key::M),
    ("N", Key::N),
    ("O", Key::O),
    ("P", Key::P),
    ("Q", Key::Q),
    ("R", Key::R),
    ("S", Key::S),
    ("T", Key::T),
    ("U", Key::U),
    ("V", Key::V),
    ("W", Key::W),
    ("X", Key::X),
    ("Y", Key::Y),
    ("Z", Key::Z),
    ("0", Key::Num0),
    ("1", Key::Num1),
    ("2", Key::Num2),
    ("3", Key::Num3),
    ("4", Key::Num4),
    ("5", Key::Num5),
    ("6", Key::Num6),
    ("7", Key::Num7),
    ("8", Key::Num8),
    ("9", Key::Num9),
    ("F1", Key::F1),
    ("F2", Key::F2),
    ("F3", Key::F3),
    ("F4", Key::F4),
    ("F5", Key::F5),
    ("F6", Key::F6),
    ("F7", Key::F7),
    ("F8", Key::F8),
    ("F9", Key::F9),
    ("F10", Key::F10),
    ("F11", Key::F11),
    ("F12", Key::F12),
    ("Tab", Key::Tab),
    ("Space", Key::Space),
    ("Enter", Key::Enter),
    ("Escape", Key::Escape),
    ("Backspace", Key::Backspace),
    ("Delete", Key::Delete),
    ("Insert", Key::Insert),
    ("Home", Key::Home),
    ("End", Key::End),
    ("PageUp", Key::PageUp),
    ("PageDown", Key::PageDown),
    ("Up", Key::ArrowUp),
    ("Down", Key::ArrowDown),
    ("Left", Key::ArrowLeft),
    ("Right", Key::ArrowRight),
    ("`", Key::Backtick),
    ("=", Key::Equals),
    ("-", Key::Minus),
    (",", Key::Comma),
    (".", Key::Period),
    ("/", Key::Slash),
    (";", Key::Semicolon),
    ("'", Key::Quote),
    ("[", Key::OpenBracket),
    ("]", Key::CloseBracket),
    ("\\", Key::Backslash),
];

fn egui_key(name: &str) -> Option<Key> {
    KEYS.iter().find(|(n, _)| *n == name).map(|(_, k)| *k)
}

fn name_of(key: Key) -> Option<&'static str> {
    KEYS.iter().find(|(_, k)| *k == key).map(|(n, _)| *n)
}

fn modifiers(c: &core::Combo) -> Modifiers {
    let mut m = Modifiers::NONE;
    if c.ctrl {
        m |= Modifiers::CTRL;
    }
    if c.alt {
        m |= Modifiers::ALT;
    }
    if c.shift {
        m |= Modifiers::SHIFT;
    }
    m
}

/// What the config says, resolved: the keys of every action.
struct Resolved {
    config: BTreeMap<String, String>,
    keys: Vec<(&'static str, Option<core::Combo>)>,
}

static CURRENT: Mutex<Option<Resolved>> = Mutex::new(None);
/// A shortcut is being typed in Settings: no action may fire meanwhile.
static CAPTURING: AtomicBool = AtomicBool::new(false);

fn resolve(config: &BTreeMap<String, String>) -> Resolved {
    Resolved {
        config: config.clone(),
        keys: core::effective(config)
            .into_iter()
            .map(|(a, c)| (a.id, c))
            .collect(),
    }
}

/// Use what the config says (called every frame; does nothing when it did not change).
pub fn set(config: &BTreeMap<String, String>) {
    if let Ok(mut cur) = CURRENT.lock() {
        if cur.as_ref().is_some_and(|r| &r.config == config) {
            return;
        }
        *cur = Some(resolve(config));
    }
}

fn combo(id: &str) -> Option<core::Combo> {
    let mut cur = CURRENT.lock().ok()?;
    let r = cur.get_or_insert_with(|| resolve(&BTreeMap::new()));
    r.keys
        .iter()
        .find(|(i, _)| *i == id)
        .and_then(|(_, c)| c.clone())
}

/// The keys of an action as text, "Ctrl+Tab", or "—" when it is off.
pub fn text(id: &str) -> String {
    combo(id).map_or_else(|| "—".to_string(), |c| c.text())
}

pub fn set_capturing(on: bool) {
    CAPTURING.store(on, Ordering::Relaxed);
}

/// Was this action's key pressed this frame? (It is taken, so nothing else sees it.)
pub fn pressed(ui: &egui::Ui, id: &str) -> bool {
    if CAPTURING.load(Ordering::Relaxed) {
        return false;
    }
    let Some(c) = combo(id) else { return false };
    let Some(key) = egui_key(&c.key) else {
        return false;
    };
    let m = modifiers(&c);
    ui.input_mut(|i| {
        // "=" is "+" on most keyboards: the bigger-text keys work with both
        i.consume_key(m, key) || (key == Key::Equals && i.consume_key(m, Key::Plus))
    })
}

/// "Go to space 1…9": the number of the space (0 for the first) whose key was pressed.
pub fn jump(ui: &egui::Ui) -> Option<usize> {
    if CAPTURING.load(Ordering::Relaxed) {
        return None;
    }
    let c = combo("jump_space")?;
    let m = modifiers(&c);
    let digits = [
        Key::Num1,
        Key::Num2,
        Key::Num3,
        Key::Num4,
        Key::Num5,
        Key::Num6,
        Key::Num7,
        Key::Num8,
        Key::Num9,
    ];
    ui.input_mut(|i| digits.iter().position(|k| i.consume_key(m, *k)))
}

/// What a key press typed into the "new shortcut" box means.
pub enum Typed {
    /// A usable combination.
    Combo(core::Combo),
    /// Escape: leave it as it was.
    Cancel,
    /// Keys that cannot be a shortcut (say why).
    No(String),
}

/// Look at this frame's key presses for a new shortcut. None while nothing was pressed.
pub fn typed(ui: &egui::Ui) -> Option<Typed> {
    ui.input(|i| {
        for e in &i.events {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers: m,
                ..
            } = e
            else {
                continue;
            };
            if *key == Key::Escape && !m.ctrl && !m.alt && !m.shift {
                return Some(Typed::Cancel);
            }
            let Some(name) = name_of(*key) else {
                return Some(Typed::No("That key cannot be used.".into()));
            };
            let c = core::Combo {
                ctrl: m.ctrl,
                alt: m.alt,
                shift: m.shift,
                key: name.to_string(),
            };
            // the same rule as the config: a letter or digit needs Ctrl or Alt
            return Some(match core::parse(&c.text()) {
                Some(_) => Typed::Combo(c),
                None => {
                    Typed::No("Hold Ctrl or Alt with it (only F1…F12 can be used alone).".into())
                }
            });
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_name_the_config_allows_is_a_real_key_and_back() {
        for n in core::key_names() {
            let k = egui_key(&n).unwrap_or_else(|| panic!("{n} has no key"));
            assert_eq!(name_of(k), Some(n.as_str()), "{n}");
        }
        assert_eq!(KEYS.len(), core::key_names().len(), "no extra names");
    }

    // one test: they share the global the window reads
    #[test]
    fn the_defaults_are_the_keys_the_window_always_had_and_the_config_changes_them() {
        set(&BTreeMap::new());
        assert_eq!(text("next_tab"), "Ctrl+Tab");
        assert_eq!(text("prev_tab"), "Ctrl+Shift+Tab");
        assert_eq!(text("manual"), "F1");
        assert_eq!(text("last_space"), "Ctrl+`");
        assert_eq!(text("find"), "Ctrl+Shift+F");
        let c = combo("move_tab_right").unwrap();
        assert_eq!(modifiers(&c), Modifiers::CTRL | Modifiers::SHIFT);
        assert_eq!(egui_key(&c.key), Some(Key::PageDown));

        let mut m = BTreeMap::new();
        m.insert("next_tab".to_string(), "Alt+Right".to_string());
        m.insert("manual".to_string(), String::new());
        set(&m);
        assert_eq!(text("next_tab"), "Alt+Right");
        assert_eq!(text("manual"), "—");
        assert_eq!(text("prev_tab"), "Ctrl+Shift+Tab", "the rest is as it was");
        set(&BTreeMap::new());
        assert_eq!(text("next_tab"), "Ctrl+Tab");
    }
}
