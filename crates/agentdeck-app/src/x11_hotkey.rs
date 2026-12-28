//! The show/hide hotkey on Linux: the key combination is grabbed on the X server's root window,
//! so it arrives here whichever program has the keyboard. X11 sessions only: Wayland lets no
//! program take keys from the others.

use std::sync::{Arc, Mutex, OnceLock};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, GrabMode, Keycode, ModMask};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

struct State {
    conn: Arc<RustConnection>,
    root: u32,
    grabbed: Mutex<Option<(Keycode, u16)>>,
}

/// Whether this session can have a global hotkey.
pub fn supported() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_some()
}

/// Caps Lock and Num Lock must not matter: the key is grabbed with each on and off.
const LOCKS: [u16; 4] = [0, 0x02, 0x10, 0x12];

/// The connection and the thread that reads key presses from it (made once).
fn state(pressed: fn()) -> Option<&'static State> {
    static STATE: OnceLock<Option<State>> = OnceLock::new();
    STATE
        .get_or_init(|| {
            let (conn, screen) = x11rb::connect(None).ok()?;
            let root = conn.setup().roots.get(screen)?.root;
            let conn = Arc::new(conn);
            let events = conn.clone();
            std::thread::Builder::new()
                .name("hotkey".into())
                .spawn(move || {
                    // a held key repeats as release + press at the same moment
                    let mut released = 0;
                    while let Ok(e) = events.wait_for_event() {
                        match e {
                            Event::KeyPress(k) if k.time != released => pressed(),
                            Event::KeyRelease(k) => released = k.time,
                            _ => {}
                        }
                    }
                })
                .ok()?;
            Some(State {
                conn,
                root,
                grabbed: Mutex::new(None),
            })
        })
        .as_ref()
}

/// The X name (keysym) of a key as `notify::parse_hotkey` gives it (Windows' key codes).
fn keysym(vk: u32) -> Option<u32> {
    Some(match vk {
        0x20 => 0x20,
        0x09 => 0xff09,
        0x0D => 0xff0d,
        0x1B => 0xff1b,
        0xC0 => 0x60,
        0x24 => 0xff50,
        0x23 => 0xff57,
        0x2D => 0xff63,
        0x30..=0x39 => vk,
        0x41..=0x5A => vk + 0x20,
        0x70..=0x87 => 0xffbe + (vk - 0x70),
        _ => return None,
    })
}

/// parse_hotkey's modifiers (Alt 1, Ctrl 2, Shift 4, Win 8) as X's.
fn modifiers(mods: u32) -> u16 {
    let mut m = 0u16;
    for (ours, x) in [
        (1, ModMask::M1),
        (2, ModMask::CONTROL),
        (4, ModMask::SHIFT),
        (8, ModMask::M4),
    ] {
        if mods & ours != 0 {
            m |= u16::from(x);
        }
    }
    m
}

fn keycode(conn: &RustConnection, sym: u32) -> Option<Keycode> {
    let setup = conn.setup();
    let (min, max) = (setup.min_keycode, setup.max_keycode);
    let map = conn
        .get_keyboard_mapping(min, max - min + 1)
        .ok()?
        .reply()
        .ok()?;
    let per = map.keysyms_per_keycode as usize;
    map.keysyms
        .chunks(per)
        .position(|syms| syms.contains(&sym))
        .map(|i| min + i as u8)
}

/// Take `key` (None: only let go of the one held). False when another program has it.
pub fn set(key: Option<(u32, u32)>, pressed: fn()) -> bool {
    if key.is_none() && !supported() {
        return true;
    }
    let Some(s) = state(pressed) else {
        return key.is_none();
    };
    let Ok(mut held) = s.grabbed.lock() else {
        return false;
    };
    if let Some((code, mods)) = held.take() {
        for lock in LOCKS {
            let _ = s.conn.ungrab_key(code, s.root, ModMask::from(mods | lock));
        }
        let _ = s.conn.flush();
    }
    let Some((mods, vk)) = key else {
        return true;
    };
    let Some(code) = keysym(vk).and_then(|k| keycode(&s.conn, k)) else {
        return false;
    };
    let mods = modifiers(mods);
    let ok = LOCKS.iter().all(|lock| {
        s.conn
            .grab_key(
                true,
                s.root,
                ModMask::from(mods | lock),
                code,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )
            .ok()
            .is_some_and(|c| c.check().is_ok())
    });
    *held = Some((code, mods));
    let _ = s.conn.flush();
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_as_x_names_them() {
        assert_eq!(keysym(0x41), Some(0x61), "a");
        assert_eq!(keysym(0x74), Some(0xffc2), "F5");
        assert_eq!(keysym(0x20), Some(0x20), "space");
        assert_eq!(modifiers(2 | 4), 0x05, "ctrl+shift");
    }
}
