# Installing AgentDeck (Linux, experimental)

For 64-bit (x86-64) desktops: Ubuntu 22.04 or newer and others of its age.

1. Install what AgentDeck needs (Ubuntu, Debian and their relatives):

       sudo apt install libwebkit2gtk-4.1-0 libgtk-3-0 libxkbcommon-x11-0 libgl1 libegl1 \
         libx11-xcb1 libxcursor1 libxi6 libxrandr2 git

   For secrets and notifications, also `libsecret-tools` and `libnotify-bin`.

2. In the unpacked folder, run `./install.sh` (no sudo). AgentDeck appears in your applications
   menu. Your configuration is created in `~/.config/agentdeck/`.

To update, press **Update** next to the gear when it shows, or run `agentdeck update`, then
restart AgentDeck. Versions before 0.1.92 can't: download the newer file and run its `install.sh`. `./install.sh --uninstall` removes it and keeps your spaces.

## What differs from Windows

- A browser tab can't be pulled out into its own window, and agents can't drive the tabs in the
  window (they use a headless Chrome or Chromium, if one is installed).
- On Wayland desktops there's no show/hide hotkey, and AgentDeck runs through XWayland.
- On GNOME, the tray icon needs the AppIndicator extension.
- With NVIDIA's driver, AgentDeck sets `WEBKIT_DISABLE_DMABUF_RENDERER=1` so browser tabs aren't
  black. Consoles you open inherit it. To choose yourself, set it before starting AgentDeck.
