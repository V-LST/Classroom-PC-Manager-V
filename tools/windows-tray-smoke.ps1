param([Parameter(Mandatory=$true)][string]$Teacher)
$ErrorActionPreference = 'Stop'
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class TraySmokeNative {
  public delegate bool EnumProc(IntPtr w, IntPtr p);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr p);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr w, out uint p);
  [DllImport("user32.dll")] public static extern int GetClassName(IntPtr w, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr w, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr w);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w, uint m, UIntPtr a, IntPtr b);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr w);
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr w, uint m, IntPtr a, IntPtr b);
  [DllImport("user32.dll")] public static extern bool GetMenuItemRect(IntPtr w, IntPtr menu, uint index, out Rect rect);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr w, out Rect rect);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Point point);
  [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out Point point);
  public static void ChooseQuit(IntPtr popup) {
    var menu = SendMessage(popup, 0x1E1, IntPtr.Zero, IntPtr.Zero);
    Rect item;
    if (menu == IntPtr.Zero || !GetMenuItemRect(IntPtr.Zero, menu, 1, out item))
      throw new Exception("Cannot locate Quit menu item");
    var target = new Point { X = (item.Left + item.Right) / 2, Y = (item.Top + item.Bottom) / 2 };
    if (WindowFromPoint(target) != popup) throw new Exception("Test menu is obscured; refusing input");
    Point previous; GetCursorPos(out previous);
    try {
      SetCursorPos(target.X, target.Y);
      System.Threading.Thread.Sleep(100);
      mouse_event(2, 0, 0, 0, UIntPtr.Zero);
      mouse_event(4, 0, 0, 0, UIntPtr.Zero);
    } finally { SetCursorPos(previous.X, previous.Y); }
  }
  public static string Describe(int pid) {
    var result = new StringBuilder();
    EnumWindows((w,p) => {
      uint owner; GetWindowThreadProcessId(w, out owner);
      if (owner == pid) {
        var cls = new StringBuilder(256); GetClassName(w,cls,256);
        var title = new StringBuilder(256); GetWindowText(w,title,256);
        result.AppendLine(cls + " visible=" + IsWindowVisible(w) + " title=" + title);
      }
      return true;
    }, IntPtr.Zero);
    return result.ToString();
  }
  public static IntPtr Find(int pid, string cls) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((w,p) => {
      uint owner; GetWindowThreadProcessId(w, out owner);
      if (owner != pid) return true;
      var name = new StringBuilder(256); GetClassName(w,name,256);
      if (!String.IsNullOrEmpty(cls)) { if (name.ToString() == cls) { found=w; return false; } }
      else {
        var title = new StringBuilder(256); GetWindowText(w,title,256);
        if (IsWindowVisible(w) && name.ToString() != "tray_icon_app" && title.Length > 0) { found=w; return false; }
      }
      return true;
    }, IntPtr.Zero);
    return found;
  }
}
'@
function Wait-Until([scriptblock]$Check, [string]$Failure) {
    $until = [DateTime]::UtcNow.AddSeconds(20)
    do {
        if (& $Check) { return }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $until)
    throw $Failure
}
$names = @('VIMORA_DEMO','VIMORA_MULTI','VIMORA_OPEN','VIMORA_SCREENSHOT','VIMORA_DEMO_CONFIG','RUST_LOG')
$previous = @{}
foreach ($name in $names) { $previous[$name] = [Environment]::GetEnvironmentVariable($name) }
$process = $null
try {
    $env:VIMORA_DEMO = '3'
    $env:RUST_LOG = 'info,vimora_tray=debug'
    $env:VIMORA_MULTI = '1'
    $env:VIMORA_OPEN = 'settings'
    Remove-Item Env:VIMORA_SCREENSHOT -ErrorAction SilentlyContinue
    $env:VIMORA_DEMO_CONFIG = Join-Path ([IO.Path]::GetTempPath()) ('vimora-tray-test-' + [Guid]::NewGuid().ToString('N'))
    Write-Output "Test log: $env:VIMORA_DEMO_CONFIG\teacher.log"
    $process = Start-Process -FilePath $Teacher -PassThru
    Wait-Until {
        $process.Refresh()
        if ($process.HasExited) { throw "Teacher exited before showing a window (exit code $($process.ExitCode))" }
        [TraySmokeNative]::Find($process.Id, $null) -ne [IntPtr]::Zero
    } 'Teacher window did not appear'
    $root = [TraySmokeNative]::Find($process.Id, $null)
    Wait-Until { [TraySmokeNative]::Find($process.Id, 'tray_icon_app') -ne [IntPtr]::Zero } 'Tray window did not appear'
    $tray = [TraySmokeNative]::Find($process.Id, 'tray_icon_app')
    foreach ($round in 1..3) {
        [void][TraySmokeNative]::PostMessage($root, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)
        Wait-Until { -not [TraySmokeNative]::IsWindowVisible($root) } 'Close did not hide teacher'
        # Native tray-icon callback: left-button-up, routed through the actual tray thread.
        [void][TraySmokeNative]::PostMessage($tray, 6002, [UIntPtr]::Zero, [IntPtr]0x202)
        Wait-Until { [TraySmokeNative]::IsWindowVisible($root) } 'Tray click did not restore teacher'
        Write-Output "Hide/restore round $round passed"
    }
    [void][TraySmokeNative]::SetForegroundWindow($root)
    [void][TraySmokeNative]::PostMessage($tray, 6002, [UIntPtr]::Zero, [IntPtr]0x205)
    Wait-Until { [TraySmokeNative]::Find($process.Id, '#32768') -ne [IntPtr]::Zero } 'Tray popup menu did not open'
    # The verified menu belongs to our own test process. Select its last item (Quit).
    # Let TrackPopupMenu enter its modal input loop before sending navigation.
    Start-Sleep -Milliseconds 300
    $popup = [TraySmokeNative]::Find($process.Id, '#32768')
    [TraySmokeNative]::ChooseQuit($popup)
    Wait-Until { $process.Refresh(); $process.HasExited } 'Tray Quit did not terminate teacher'
    Write-Output 'Tray Quit passed'
} catch {
    if ($null -ne $process) {
        Write-Output ([TraySmokeNative]::Describe($process.Id))
    }
    throw
} finally {
    # Never stop other teacher/student processes.
    if ($null -ne $process) {
        $process.Refresh()
        if (-not $process.HasExited) { Stop-Process -Id $process.Id }
    }
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $previous[$name]) }
}
