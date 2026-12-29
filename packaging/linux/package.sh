#!/usr/bin/env bash
# The Linux download: AgentDeck-<version>-linux-x64.tar.gz (and the same under a fixed name,
# for .../releases/latest/download/), each with its SHA-256. Run from the repository's top on
# Linux, after installing the build packages (see .github/workflows/release.yml).
#   packaging/linux/package.sh v1.2.3 [out-folder]
set -euo pipefail
v=$1
out=${2:-dist}
# what goes in: release-features.toml, as for Windows
features=$(sed -nE 's/^\s*([a-z_]+)\s*=\s*true.*/agentdeck-app\/\1/p' release-features.toml | paste -sd, -)
echo "features: $features"
cargo build --release -p agentdeck -p agentdeck-app --no-default-features --features "$features"
target=${CARGO_TARGET_DIR:-target}
name="AgentDeck-$v-linux-x64"
rm -rf "$out/$name"
mkdir -p "$out/$name"
cp "$target/release/agentdeck" "$target/release/agentdeck-app" README.md LICENSE "$out/$name/"
strip "$out/$name/agentdeck" "$out/$name/agentdeck-app"
cp assets/icon-256.png "$out/$name/agentdeck.png"
cp packaging/linux/INSTALL.md "$out/$name/"
install -m 755 packaging/linux/install.sh "$out/$name/install.sh"
cd "$out"
tar -czf "$name.tar.gz" "$name"
cp "$name.tar.gz" AgentDeck-linux-x64.tar.gz
sha256sum "$name.tar.gz" > "$name.tar.gz.sha256"
sha256sum AgentDeck-linux-x64.tar.gz > AgentDeck-linux-x64.tar.gz.sha256
rm -rf "$name"
