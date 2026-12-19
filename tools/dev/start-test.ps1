# Starts the debug build with its own config folder, so the maintainer's installed
# AgentDeck and its config are never touched. Prints the window's process id.
param([string]$DevHome = (Join-Path $env:TEMP 'agentdeck-dev-home'), [string[]]$AppArgs = @())
$repo = Resolve-Path (Join-Path $PSScriptRoot '..\..')
$exe = Join-Path $repo 'target\debug\agentdeck-app.exe'
if (-not (Test-Path $exe)) { "build first: cargo build"; exit 1 }
New-Item -ItemType Directory -Force $DevHome | Out-Null
$env:AGENTDECK_HOME = $DevHome
$p = if ($AppArgs.Count) { Start-Process $exe -ArgumentList $AppArgs -PassThru } else { Start-Process $exe -PassThru }
"started pid $($p.Id), AGENTDECK_HOME=$DevHome"
