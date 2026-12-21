# Opens the AgentDeck demo: the debug build (target\debug) with its own config folder in
# %TEMP%\agentdeck-demo, so your real AgentDeck and its config are not touched. Fake Claude and
# Codex panes write token lines into folders of the demo too (CLAUDE_CONFIG_DIR, CODEX_HOME), so
# no real agent, account or plan is used. Build first: cargo build. Guide: GUIDE.md.
# -Base: another folder for the demo, so two people (or agents) can each run one.
param([string]$Base = (Join-Path $env:TEMP 'agentdeck-demo'))
$repo = Resolve-Path (Join-Path $PSScriptRoot '..\..\..')
$exe = Join-Path $repo 'target\debug\agentdeck-app.exe'
if (-not (Test-Path $exe)) { 'build first: cargo build'; exit 1 }
$base = $Base
$dhome = Join-Path $base 'home'
$work = Join-Path $base 'work'
$codex = Join-Path $base 'codex'
$claude = Join-Path $base 'claude'
foreach ($d in $dhome, $work, $codex, (Join-Path $claude 'projects')) { New-Item -ItemType Directory -Force $d | Out-Null }
$readme = Join-Path $work 'README.md'
if (-not (Test-Path $readme)) { Set-Content -Encoding utf8 $readme "# Demo project`n`nA folder for the AgentDeck demo." }
$cfg = Join-Path $dhome 'agentdeck.toml'
if (-not (Test-Path $cfg)) {
    $ps = { param($f) "[`"-NoProfile`", `"-ExecutionPolicy`", `"Bypass`", `"-File`", '" + (Join-Path $PSScriptRoot $f) + "']" }
    $toml = @"
version = 1

[[spaces]]
id = "demo"
name = "Demo"
color = "#8B5CF6"
folder = '$work'

[[spaces.panes]]
id = "claude"
name = "Claude (fake)"
kind = "agent"
agent = { kind = "claude", program = "powershell", flags = $(& $ps 'fake-claude.ps1') }

[[spaces.panes]]
id = "codex"
name = "Codex (fake)"
kind = "agent"
agent = { kind = "codex", program = "powershell", flags = $(& $ps 'fake-codex.ps1') }

[[spaces.panes]]
id = "busy"
name = "busy"
color = "#EF4444"
command = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", '$(Join-Path $PSScriptRoot 'busy.ps1')']

[[spaces.panes]]
id = "short"
name = "short job"
color = "#22C55E"
command = ["powershell", "-NoProfile", "-Command", "Write-Host 'A short job: it ends in 3 seconds.'; Start-Sleep 3"]

[[spaces.panes]]
id = "shell"
name = "shell"
"@
    [IO.File]::WriteAllText($cfg, $toml)
}
$env:AGENTDECK_HOME = $dhome
$env:CODEX_HOME = $codex
$env:CLAUDE_CONFIG_DIR = $claude
$p = Start-Process $exe -PassThru
"demo started (pid $($p.Id)). Config: $cfg"
"CLI for this demo:  `$env:AGENTDECK_HOME='$dhome'; & '$(Join-Path $repo 'target\debug\agentdeck.exe')' console list"
