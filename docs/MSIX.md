# Microsoft Store (MSIX)

The Microsoft Store version of AgentDeck is an MSIX package. The Store signs it when it is
published, so it installs without "unknown publisher" warnings. The GitHub version (installer
and zip) is unchanged.

## How the Store version differs

| | GitHub version | Store version |
| --- | --- | --- |
| Updates | built-in updater (GitHub Releases) | the Microsoft Store; the updater and "Check for updates" are hidden |
| Launch with Windows | Settings checkbox (HKCU Run key) | Windows Settings > Apps > Startup ("AgentDeck", off by default) |
| `agentdeck` command | added to `PATH` by the installer | app execution alias `agentdeck.exe` (the window opens from the Start menu) |
| Configuration | `Documents\AgentDeck` | the same folder |

AgentDeck detects the package at run time (`agentdeck_core::packaged::is_packaged`). Windows
redirects a packaged app's writes to AppData and HKCU into a private copy, and that covers the
tools AgentDeck launches. The manifest excludes only the AppData folders of common developer
tools from that (`virtualization:ExcludedDirectories`: npm, pnpm, Yarn, nvm, GitHub CLI, pip, uv,
PowerShell, VS Code, Cursor, Windsurf, Zed), so a global npm install or a `gh auth login` in a
console is the same as in any other terminal. The rest of AppData and the registry stay
virtualized. This uses the restricted capability `unvirtualizedResources`; a first request that
turned virtualization off entirely (Dec 2026) was denied for not naming the folders. The
justification for the submission is in `packaging/msix/justification.md`.

## Building

Partner Center > the MSIX app > **Product identity** gives three values. Set them as repository
variables (Settings > Secrets and variables > Actions > Variables):

| Variable | Partner Center field |
| --- | --- |
| `MSIX_IDENTITY_NAME` | Package/Identity/Name |
| `MSIX_PUBLISHER` | Package/Identity/Publisher (`CN=…`) |
| `MSIX_PUBLISHER_DISPLAY_NAME` | Package/Properties/PublisherDisplayName |
| `MSIX_DISPLAY_NAME` | a product name reserved for the app (Manage app names); only the Store package uses it |

With those set, every release run also builds `AgentDeck-vX.Y.Z-store.msix` and attaches it to
the run as the `msix-store` artifact (not to the public release: it is unsigned until the Store
signs it). Upload that file in Partner Center > Packages.

Locally (needs the Windows SDK for `makeappx.exe`):

```
cargo build --release -p agentdeck -p agentdeck-app
./packaging/msix/build-msix.ps1 -Version 0.1.16 -IdentityName ... -Publisher "CN=..." -PublisherDisplayName "..."
```

`-LayoutOnly` prepares `target/msix-layout` without packing; with Windows Developer Mode on,
`Add-AppxPackage -Register target/msix-layout/AppxManifest.xml` installs it for testing
(`Remove-AppxPackage` removes it).

Tile and logo images are in `packaging/msix/Assets` (rendered with `agentdeck-icongen`).
