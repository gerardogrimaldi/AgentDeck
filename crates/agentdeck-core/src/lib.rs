//! AgentDeck core: configuration model, validation, storage in Documents\AgentDeck,
//! launching panes, the per-pane supervisor, import of old launchers.
//! No UI here; the CLI, the MCP server and the window all use this crate.

pub mod accounts;
pub mod autostart;
pub mod cdp;
pub mod console;
pub mod discover;
pub mod doctor;
pub mod edit;
pub mod editors;
pub mod firewall;
pub mod gitview;
pub mod identity;
pub mod import;
pub mod launch;
pub mod layouts;
pub mod live;
pub mod log;
pub mod logins;
pub mod manual;
pub mod merge3;
pub mod model;
pub mod packaged;
pub mod phone;
pub mod phone_tls;
pub mod push;
pub mod remote;
pub mod report;
pub mod repos;
pub mod schema;
pub mod secrets;
pub mod setup;
pub mod share;
pub mod shortcuts;
pub mod store;
pub mod supervise;
pub mod sync;
pub mod task;
pub mod telemetry;
pub mod theme;
pub mod tools;
pub mod tooluse;
pub mod update;
pub mod util;
pub mod validate;

pub use model::*;
pub use store::Home;
