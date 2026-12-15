//! Embeds the AgentDeck icon (assets/agentdeck.ico) into the Windows .exe.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/agentdeck.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/agentdeck.ico");
        res.set("ProductName", "AgentDeck");
        res.set("FileDescription", "AgentDeck command line");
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
