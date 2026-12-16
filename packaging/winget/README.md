# winget

Manifests for the [winget](https://learn.microsoft.com/windows/package-manager/) package
`GerardoGrimaldi.AgentDeck`, in the same layout as the
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) repository.

For a new version, copy the latest folder under `manifests/g/GerardoGrimaldi/AgentDeck/`, update
`PackageVersion`, the installer URL, `InstallerSha256` (the release's `.sha256` file, upper case)
and `ReleaseDate`, check it with `winget validate --manifest <folder>`, and open a pull request
to microsoft/winget-pkgs with that folder.

Once published: `winget install GerardoGrimaldi.AgentDeck` (or `winget install agentdeck`).
