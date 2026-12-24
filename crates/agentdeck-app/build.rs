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
    webview2_loader();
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

/// WebView2's loader DLL (from the webview2-com-sys crate, Microsoft's redistributable), built
/// into the app: it is loaded when a browser tab opens (src/webview2_loader.rs).
fn webview2_loader() {
    // MSVC builds link the loader in statically; only GNU builds need the DLL
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu")
        || std::env::var_os("CARGO_FEATURE_BROWSER").is_none()
    {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    let home = std::env::var_os("CARGO_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE").map(|h| std::path::PathBuf::from(h).join(".cargo"))
        });
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };
    // the version Cargo.lock uses
    let lock = std::fs::read_to_string("../../Cargo.lock").unwrap_or_default();
    let version = lock
        .split("[[package]]")
        .find(|p| p.contains("name = \"webview2-com-sys\""))
        .and_then(|p| p.lines().find_map(|l| l.strip_prefix("version = \"")))
        .map(|v| v.trim_end_matches('"').to_string());
    let found = home.zip(version).and_then(|(h, v)| {
        std::fs::read_dir(h.join("registry").join("src"))
            .ok()?
            .flatten()
            .find_map(|d| {
                let f = d
                    .path()
                    .join(format!("webview2-com-sys-{v}"))
                    .join(arch)
                    .join("WebView2Loader.dll");
                f.is_file().then_some(f)
            })
    });
    let dest = out.join("WebView2Loader.dll");
    match found {
        Some(f) => {
            println!("cargo:rerun-if-changed={}", f.display());
            let _ = std::fs::copy(&f, &dest);
        }
        None => {
            println!("cargo:warning=WebView2Loader.dll not found: browser tabs will need it beside the program");
            let _ = std::fs::write(&dest, b"");
        }
    }
    println!("cargo:rerun-if-changed=../../Cargo.lock");
}
