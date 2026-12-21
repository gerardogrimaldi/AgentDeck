# Pretends to be Codex for the AgentDeck demo. It talks to no one: each answer only writes
# Codex-style lines (token counts, plan use) into $env:CODEX_HOME\sessions, so AgentDeck's
# bottom bar has something to show.
$now = Get-Date
$dir = Join-Path (Join-Path (Join-Path (Join-Path $env:CODEX_HOME 'sessions') $now.ToString('yyyy')) $now.ToString('MM')) $now.ToString('dd')
New-Item -ItemType Directory -Force $dir | Out-Null
$id = [guid]::NewGuid().ToString()
$epoch = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
$h5Reset = $epoch + 3600 + 42 * 60
$weekReset = $epoch + 5 * 86400 + 2 * 3600
$file = Join-Path $dir ('rollout-' + $now.ToString('yyyy-MM-ddTHH-mm-ss') + "-$id.jsonl")
function Stamp { (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ss.fffZ') }
function Add-Line($o) { [IO.File]::AppendAllText($file, ($o | ConvertTo-Json -Depth 8 -Compress) + "`n") }
Add-Line @{ timestamp = (Stamp); type = 'session_meta'; payload = @{ id = $id; cwd = (Get-Location).Path } }

$total = 0; $inTok = 0; $cached = 0; $out = 0; $h5 = 12.0; $week = 41.0; $turn = 0
Write-Host 'Fake Codex (AgentDeck demo). Type anything and press Enter: each answer adds tokens and plan use.' -ForegroundColor Green
while ($true) {
    $q = Read-Host '>'
    $turn++
    $lastIn = 20000 + $turn * 6000
    $lastCached = $lastIn - 1500
    $lastOut = 300 + (Get-Random -Maximum 600)
    $inTok += $lastIn; $cached += $lastCached; $out += $lastOut; $total += $lastIn + $lastOut
    $h5 = [math]::Min(100, $h5 + 9); $week = [math]::Min(100, $week + 2)
    Add-Line @{ timestamp = (Stamp); type = 'turn_context'; payload = @{ model = 'gpt-demo' } }
    Add-Line @{ timestamp = (Stamp); type = 'event_msg'; payload = @{
        type = 'token_count'
        info = @{
            total_token_usage = @{ input_tokens = $inTok; cached_input_tokens = $cached; output_tokens = $out; total_tokens = $total }
            last_token_usage = @{ input_tokens = $lastIn; cached_input_tokens = $lastCached; output_tokens = $lastOut; total_tokens = $lastIn + $lastOut }
            model_context_window = 400000
        }
        rate_limits = @{
            primary = @{ used_percent = $h5; window_minutes = 300; resets_at = $h5Reset }
            secondary = @{ used_percent = $week; window_minutes = 10080; resets_at = $weekReset }
        }
    } }
    Write-Host "Sure. (pretend answer $turn to: $q)" -ForegroundColor Cyan
}
