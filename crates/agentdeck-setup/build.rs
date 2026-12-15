//! Embeds the payload (agentdeck.exe + agentdeck-app.exe) and the icon.
//!
//! The release workflow builds the two programs first and then this crate with
//! `AGENTDECK_PAYLOAD_DIR=target/release`. Without it (a normal `cargo build`) the setup
//! is built without a payload and says so instead of installing.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=AGENTDECK_PAYLOAD_DIR");
    println!("cargo:rerun-if-changed=../../assets/agentdeck.ico");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let mut have = true;
    for name in ["agentdeck.exe", "agentdeck-app.exe"] {
        let dest = out.join(name);
        // relative paths are taken from the repo root (two levels above this crate)
        let payload = std::env::var("AGENTDECK_PAYLOAD_DIR").ok().map(|d| {
            let p = PathBuf::from(d);
            if p.is_absolute() {
                p
            } else {
                PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
                    .join("../..")
                    .join(p)
            }
        });
        match payload {
            Some(dir) if dir.join(name).is_file() => {
                let src = dir.join(name);
                println!("cargo:rerun-if-changed={}", src.display());
                std::fs::copy(&src, &dest).expect("copy payload");
            }
            _ => {
                std::fs::write(&dest, b"").expect("write empty payload");
                have = false;
            }
        }
    }
    if !have {
        println!("cargo:rustc-cfg=no_payload");
    }
    println!("cargo::rustc-check-cfg=cfg(no_payload)");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/agentdeck.ico");
        res.set("FileDescription", "AgentDeck Setup");
        res.set("ProductName", "AgentDeck");
        res.set(
            "CompanyName",
            "AgentDeck (github.com/gerardogrimaldi/AgentDeck)",
        );
        res.set("LegalCopyright", "MIT License");
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed the icon: {e}");
        }
    }
}
