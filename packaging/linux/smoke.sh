#!/usr/bin/env bash
# Try the download on a clean system, as someone would: the packages INSTALL.md names, then
# install.sh, then start it on a virtual screen and open a browser tab.
#   docker run --rm -v "$PWD:/src:ro" ubuntu:24.04 bash /src/packaging/linux/smoke.sh
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
# exactly the line in INSTALL.md, so a package it forgets shows up here
needs=$(sed -n '/sudo apt install/,/^$/p' /src/packaging/linux/INSTALL.md | sed 's/.*sudo apt install//; s/\\//g')
apt-get install -y -qq --no-install-recommends $needs xvfb dbus-x11 >/dev/null
useradd -m t
mkdir /tmp/try
cd /tmp/try
(cd /src/dist && sha256sum -c ./*.sha256)
tar -xzf /src/dist/AgentDeck-linux-x64.tar.gz
chown -R t /tmp/try
su t -s /bin/bash <<'USER'
set -euo pipefail
export HOME=/home/t SHELL=/bin/bash
cd /tmp/try/AgentDeck-*/
./install.sh | tee /tmp/try/install.log
if grep -q "libraries are missing" /tmp/try/install.log; then exit 1; fi
export PATH="$HOME/.local/bin:$PATH"
agentdeck --version
agentdeck init >/dev/null
mkdir -p "$HOME/demo"
agentdeck space add demo --folder "$HOME/demo" >/dev/null
echo '<title>smoke</title><h1>Hello</h1>' > "$HOME/p.html"
Xvfb :9 -screen 0 1280x800x24 >/dev/null 2>&1 &
export DISPLAY=:9
sleep 2
eval "$(dbus-launch --sh-syntax)"
agentdeck-app > /tmp/try/app.log 2>&1 &
app=$!
sleep 10
if ! agentdeck browser open --space demo "file://$HOME/p.html" || ! sleep 5 || ! kill -0 "$app"; then
    cat /tmp/try/app.log
    exit 1
fi
./install.sh --uninstall
[ ! -e "$HOME/.local/bin/agentdeck-app" ]
kill "$app"
echo "smoke test passed"
USER
