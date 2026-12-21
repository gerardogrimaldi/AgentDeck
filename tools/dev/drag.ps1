# Drags in the test window from (X1,Y1) to (X2,Y2) (pixels from the window's top left; the end may
# be outside the window). Only when the test window is in front, like click.ps1.
param([int]$ProcId, [int]$X1, [int]$Y1, [int]$X2, [int]$Y2)
Add-Type 'using System; using System.Runtime.InteropServices; public class D { [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y); [DllImport("user32.dll")] public static extern void mouse_event(uint f,int x,int y,uint d,IntPtr e); [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r); public struct RECT { public int L, T, R, B; } }'
[D]::SetProcessDPIAware() | Out-Null
$h = (Get-Process -Id $ProcId).MainWindowHandle
[D]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 400
if ([D]::GetForegroundWindow() -ne $h) { "not in front, no drag"; exit 1 }
$r = New-Object D+RECT; [D]::GetWindowRect($h, [ref]$r) | Out-Null
[D]::SetCursorPos($r.L + $X1, $r.T + $Y1) | Out-Null; Start-Sleep -Milliseconds 200
[D]::mouse_event(2,0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 150
for ($i = 1; $i -le 20; $i++) {
    $x = $r.L + $X1 + ($X2 - $X1) * $i / 20; $y = $r.T + $Y1 + ($Y2 - $Y1) * $i / 20
    [D]::SetCursorPos([int]$x, [int]$y) | Out-Null; Start-Sleep -Milliseconds 30
}
Start-Sleep -Milliseconds 150; [D]::mouse_event(4,0,0,0,[IntPtr]::Zero)
"dragged"
