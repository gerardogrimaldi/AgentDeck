# Installs the latest AgentDeck for the current user.
#   irm https://raw.githubusercontent.com/gerardogrimaldi/AgentDeck/main/install.ps1 | iex
# Downloads the setup from the latest GitHub release, checks its SHA-256 and runs it silently.

& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $base = 'https://github.com/gerardogrimaldi/AgentDeck/releases/latest/download'
    $exe = Join-Path $env:TEMP 'AgentDeck-Setup.exe'

    Write-Host 'Downloading AgentDeck...'
    Invoke-WebRequest -UseBasicParsing "$base/AgentDeck-Setup.exe" -OutFile $exe
    $sum = (Invoke-WebRequest -UseBasicParsing "$base/AgentDeck-Setup.exe.sha256").Content
    if ($sum -is [byte[]]) { $sum = [Text.Encoding]::ASCII.GetString($sum) }
    $expected = ($sum.Trim() -split '\s+')[0]
    $actual = (Get-FileHash $exe -Algorithm SHA256).Hash
    if ($actual -ne $expected) {
        Remove-Item $exe -ErrorAction SilentlyContinue
        throw "Checksum mismatch: the download is not the published file. Nothing was installed."
    }

    Write-Host 'Installing...'
    $p = Start-Process $exe -ArgumentList '--silent' -Wait -PassThru
    Remove-Item $exe -ErrorAction SilentlyContinue
    if ($p.ExitCode -ne 0) { throw "The installer stopped with exit code $($p.ExitCode) (see docs/INSTALLER.md)." }

    Write-Host 'AgentDeck is installed. Open it from the Start menu, or run "agentdeck" in a new terminal.'
}
