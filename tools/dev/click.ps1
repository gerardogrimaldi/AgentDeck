param([int]$ProcId, [int]$X, [int]$Y)
Add-Type 'using System; using System.Runtime.InteropServices; public class C { [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y); [DllImport("user32.dll")] public static extern void mouse_event(uint f,int x,int y,uint d,IntPtr e); [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r); public struct RECT { public int L, T, R, B; } }'
[C]::SetProcessDPIAware() | Out-Null
$h = (Get-Process -Id $ProcId).MainWindowHandle
[C]::SetForegroundWindow($h) | Out-Null; Start-Sleep -Milliseconds 400
if ([C]::GetForegroundWindow() -ne $h) { "not in front, no click"; exit 1 }
$r = New-Object C+RECT; [C]::GetWindowRect($h, [ref]$r) | Out-Null
[C]::SetCursorPos($r.L + $X, $r.T + $Y) | Out-Null; Start-Sleep -Milliseconds 200
[C]::mouse_event(2,0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 60; [C]::mouse_event(4,0,0,0,[IntPtr]::Zero)
"clicked"
