# Pretends to be Claude Code for the AgentDeck demo. It talks to no one: each answer only
# writes a Claude-style reply line (model, token counts) into
# $env:CLAUDE_CONFIG_DIR\projects\<folder>, so AgentDeck's bottom bar has something to show.
$cwd = (Get-Location).Path
$name = -join ($cwd.ToCharArray() | ForEach-Object { if ($_ -match '[A-Za-z0-9]') { $_ } else { '-' } })
$dir = Join-Path (Join-Path $env:CLAUDE_CONFIG_DIR 'projects') $name
New-Item -ItemType Directory -Force $dir | Out-Null
$file = Join-Path $dir ([guid]::NewGuid().ToString() + '.jsonl')
function Stamp { (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ss.fffZ') }
function Add-Line($o) { [IO.File]::AppendAllText($file, ($o | ConvertTo-Json -Depth 8 -Compress) + "`n") }
Add-Line @{ type = 'user'; timestamp = (Stamp); cwd = $cwd; message = @{ content = 'hello' } }

$id = [IO.Path]::GetFileNameWithoutExtension($file)
# like Claude's status line: after each answer the plan limits go to `agentdeck statusline`
$cli = Join-Path $PSScriptRoot '..\..\..\target\debug\agentdeck.exe'
$limitsDir = Join-Path $env:AGENTDECK_HOME 'state\claude-limits'
$epoch = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
$h5Reset = $epoch + 2 * 3600 + 17 * 60
$weekReset = $epoch + 3 * 86400 + 5 * 3600
function Send-Limits($h5, $week) {
    $o = @{ session_id = $id; rate_limits = @{
        five_hour = @{ used_percentage = $h5; resets_at = $h5Reset }
        seven_day = @{ used_percentage = $week; resets_at = $weekReset } } }
    ($o | ConvertTo-Json -Depth 5 -Compress) | & $cli statusline --dir $limitsDir
}

$turn = 0
Write-Host 'Fake Claude (AgentDeck demo). Type anything and press Enter: each answer adds tokens and cost.' -ForegroundColor Yellow
while ($true) {
    $q = Read-Host '>'
    $turn++
    Add-Line @{ type = 'assistant'; timestamp = (Stamp); message = @{
        id = "msg_demo_$turn"; model = 'claude-opus-5-5'
        usage = @{
            input_tokens = 40; cache_creation_input_tokens = 3000; cache_read_input_tokens = 30000 + $turn * 25000
            output_tokens = 500 + (Get-Random -Maximum 1500)
            cache_creation = @{ ephemeral_1h_input_tokens = 3000; ephemeral_5m_input_tokens = 0 }
        }
    } }
    Send-Limits ([math]::Min(100, 22 + $turn * 9)) ([math]::Min(100, 48 + $turn * 4))
    Write-Host "Sure. (pretend answer $turn to: $q)" -ForegroundColor Cyan
}
