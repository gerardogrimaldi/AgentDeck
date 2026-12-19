# Keeps one CPU core busy for 6 seconds, rests 6 seconds, again and again: something to see in
# the bottom bar's CPU history (hover over it). Close the tab to stop it.
Write-Host 'Busy for 6 s, resting 6 s, repeating. Hover over the CPU numbers in the bottom bar.'
while ($true) {
    $end = (Get-Date).AddSeconds(6)
    while ((Get-Date) -lt $end) { $null = [math]::Sqrt(12345) }
    Start-Sleep 6
}
