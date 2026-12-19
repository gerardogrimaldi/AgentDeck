param([int]$ProcId)
Add-Type 'using System; using System.Runtime.InteropServices; public class X { [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l); }'
$h = (Get-Process -Id $ProcId).MainWindowHandle
[X]::PostMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null; "posted"
