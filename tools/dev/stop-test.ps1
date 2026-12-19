# Stops ONLY the test copy: programs running from this repo's target folder, and the
# consoles they started (the way a PC restart would). The installed AgentDeck is not
# touched. Run before rebuilding (the console host locks the exe) or to fake a reboot.
param([string]$DevHome = (Join-Path $env:TEMP 'agentdeck-dev-home'))
$target = (Join-Path (Resolve-Path (Join-Path $PSScriptRoot '..\..')) 'target') + '\*'
$t = @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -like $target })
$t | Where-Object { $_.CommandLine -like '*exec-pane*' } | ForEach-Object { taskkill /PID $_.ProcessId /T /F | Out-Null }
$t | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
Remove-Item (Join-Path $DevHome 'state\host.json') -ErrorAction SilentlyContinue
"test copy stopped ($($t.Count) processes)"
