param(
    [Parameter(Mandatory=$true)][string]$Teacher,
    [Parameter(Mandatory=$true)][string]$Output,
    [ValidateSet('menu','editor','toolbar','timer','poll','test')][string]$View = 'menu',
    [int]$ClickX = -1,
    [int]$ClickY = -1,
    [switch]$EnterSeven
)
# Isolated demo only. Never touches installed student software or confirms execution.
$ErrorActionPreference = 'Stop'
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class FavoritesSmokeNative {
  [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr w, ref Point point);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Point point);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w, out uint p);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr w);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out Point p);
  [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
  public static void Click(IntPtr w, int pid, int x, int y) {
    if (w == IntPtr.Zero) throw new Exception("No demo window");
    SetForegroundWindow(w);
    var point = new Point { X=x, Y=y };
    if (!ClientToScreen(w, ref point)) throw new Exception("Cannot map click");
    uint owner;
    GetWindowThreadProcessId(WindowFromPoint(point), out owner);
    if (owner != pid) throw new Exception("Demo window is obscured; refusing input");
    Point previous; GetCursorPos(out previous);
    try {
      SetCursorPos(point.X, point.Y);
      System.Threading.Thread.Sleep(150);
      mouse_event(2,0,0,0,UIntPtr.Zero);
      System.Threading.Thread.Sleep(120);
      mouse_event(4,0,0,0,UIntPtr.Zero);
      System.Threading.Thread.Sleep(150);
    } finally { SetCursorPos(previous.X, previous.Y); }
  }
}
'@
$names = @('VIMORA_DEMO','VIMORA_MULTI','VIMORA_OPEN','VIMORA_MENU','VIMORA_SCREENSHOT','VIMORA_SCREENSHOT_DELAY','VIMORA_DEMO_CONFIG')
$previous = @{}
foreach ($name in $names) { $previous[$name] = [Environment]::GetEnvironmentVariable($name) }
$process = $null
try {
    $env:VIMORA_DEMO = '14'
    $env:VIMORA_MULTI = '1'
    $env:VIMORA_DEMO_CONFIG = Join-Path $PSScriptRoot 'fixtures\favorites'
    $env:VIMORA_SCREENSHOT = $Output
    $env:VIMORA_SCREENSHOT_DELAY = '10'
    [Environment]::SetEnvironmentVariable('VIMORA_MENU', $null)
    [Environment]::SetEnvironmentVariable('VIMORA_OPEN', $null)
    if ($View -eq 'menu') { $env:VIMORA_MENU = '1' }
    if ($View -eq 'editor') { $env:VIMORA_OPEN = 'settings:favorites' }
    if ($View -in @('timer','poll','test')) { $env:VIMORA_OPEN = "lesson:$View" }
    $process = Start-Process -FilePath $Teacher -PassThru
    if ($ClickX -ge 0 -and $ClickY -ge 0) {
        # Wait for the known demo menu startup, not a background job poll.
        Start-Sleep -Seconds 6
        $process.Refresh()
        if ($process.HasExited) { throw 'Demo exited before interaction' }
        [FavoritesSmokeNative]::Click($process.MainWindowHandle, $process.Id, $ClickX, $ClickY)
        if ($EnterSeven) {
            [FavoritesSmokeNative]::Click($process.MainWindowHandle, $process.Id, $ClickX, $ClickY)
            if ([FavoritesSmokeNative]::GetForegroundWindow() -ne $process.MainWindowHandle) { throw 'Demo is not foreground; refusing keyboard input' }
            Add-Type -AssemblyName System.Windows.Forms
            [System.Windows.Forms.SendKeys]::SendWait('^a7{ENTER}')
        }
    }
    if (-not $process.WaitForExit(25000)) { throw 'Demo screenshot timed out' }
    if ($process.ExitCode -ne 0) { throw "Demo failed: $($process.ExitCode)" }
    Write-Output "Screenshot: $Output"
} finally {
    if ($null -ne $process) {
        $process.Refresh()
        if (-not $process.HasExited) { Stop-Process -Id $process.Id }
    }
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $previous[$name]) }
}
