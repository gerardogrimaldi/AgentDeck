//! Embeds the AgentDeck icon (assets/agentdeck.ico) into the Windows .exe, and this
//! version's release notes (docs/releases/v<version>.md) for the "What's new" panel.
fn main() {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let notes = format!("../../docs/releases/v{version}.md");
    println!("cargo:rerun-if-changed={notes}");
    let text = std::fs::read_to_string(&notes).unwrap_or_default();
    if let Ok(out) = std::env::var("OUT_DIR") {
        let _ = std::fs::write(std::path::Path::new(&out).join("release-notes.md"), text);
    }
    println!("cargo:rerun-if-changed=../../assets/agentdeck.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/agentdeck.ico");
        res.set("ProductName", "AgentDeck");
        res.set("FileDescription", "AgentDeck");
        res.set(
            "CompanyName",
            "AgentDeck (github.com/gerardogrimaldi/AgentDeck)",
        );
        res.set("LegalCopyright", "MIT License");
        if let Err(e) = res.compile() {
            // never fail the build over an icon
            println!("cargo:warning=could not embed the icon: {e}");
        }
    }
}
