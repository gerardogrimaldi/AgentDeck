//! The tray icon on Linux: a StatusNotifierItem (KDE, GNOME with the AppIndicator extension,
//! Xfce, Cinnamon…), with the same menu as on Windows. What the menu picks goes through the
//! same flags as the Windows tray (notify.rs), so the app handles both the same way.

use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
use ksni::{Icon, MenuItem, ToolTip};

pub struct DeckTray {
    pub tip: String,
}

/// The app's icon (32 px) as the tray wants it: ARGB, big-endian.
fn icon() -> Vec<Icon> {
    let Ok(img) = image::load_from_memory(include_bytes!("../../../assets/icon-32.png")) else {
        return Vec::new();
    };
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let data = rgba
        .pixels()
        .flat_map(|p| [p[3], p[0], p[1], p[2]])
        .collect();
    vec![Icon {
        width: w as i32,
        height: h as i32,
        data,
    }]
}

impl ksni::Tray for DeckTray {
    fn id(&self) -> String {
        "agentdeck".into()
    }
    fn title(&self) -> String {
        "AgentDeck".into()
    }
    fn icon_pixmap(&self) -> Vec<Icon> {
        icon()
    }
    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: if self.tip.is_empty() {
                "AgentDeck".into()
            } else {
                self.tip.clone()
            },
            ..Default::default()
        }
    }
    // the desktop's tray (its StatusNotifierWatcher) came back or went away (a panel restarted):
    // while it's gone the window isn't hidden to it, nothing would bring it back
    fn watcher_online(&self) {
        crate::notify::tray_shown(true);
    }
    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        crate::notify::tray_shown(false);
        true
    }
    // a left click brings the window up
    fn activate(&mut self, _x: i32, _y: i32) {
        crate::notify::bring_up();
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items: Vec<MenuItem<Self>> = vec![
            StandardItem {
                label: "Open AgentDeck".into(),
                activate: Box::new(|_| crate::notify::bring_up()),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
        ];
        // one submenu per space: Open, and Start or Stop
        for (id, name, running) in crate::notify::tray_spaces() {
            let label = if running > 0 {
                format!("{name}  ({running} running)")
            } else {
                name
            };
            let (open, other) = (id.clone(), id);
            let mut sub: Vec<MenuItem<Self>> = vec![StandardItem {
                label: "Open".into(),
                activate: Box::new(move |_| {
                    crate::notify::pick_space(&open, crate::notify::SpaceAction::Open)
                }),
                ..Default::default()
            }
            .into()];
            let act = if running > 0 {
                crate::notify::SpaceAction::Stop
            } else {
                crate::notify::SpaceAction::Start
            };
            sub.push(
                StandardItem {
                    label: if running > 0 { "Stop" } else { "Start" }.into(),
                    activate: Box::new(move |_| crate::notify::pick_space(&other, act)),
                    ..Default::default()
                }
                .into(),
            );
            items.push(
                SubMenu {
                    label,
                    submenu: sub,
                    ..Default::default()
                }
                .into(),
            );
        }
        items.extend([
            MenuItem::Separator,
            CheckmarkItem {
                label: "Pause notifications".into(),
                checked: crate::notify::paused(),
                activate: Box::new(|_| crate::notify::toggle_paused()),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Settings…".into(),
                activate: Box::new(|_| crate::notify::pick_settings()),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit AgentDeck".into(),
                activate: Box::new(|_| crate::notify::pick_quit()),
                ..Default::default()
            }
            .into(),
        ]);
        items
    }
}

/// Put the icon in the tray; None when the desktop has no tray (no StatusNotifierWatcher).
pub fn spawn() -> Option<ksni::blocking::Handle<DeckTray>> {
    DeckTray { tip: String::new() }.spawn().ok()
}
