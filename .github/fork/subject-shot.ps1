# Fork only: opens a built Arke on a folder of sample Outlook messages (.github/fork/mails, made
# with arke_formats::outlook_msg::fixtures, no real mail) with the Subject column on, and saves a
# screenshot of its window to shots/. Adapted from tools/window-shots.ps1.
param([Parameter(Mandatory)] [string] $Exe)
$ErrorActionPreference = 'Stop'
$out = Join-Path $PWD 'shots'
New-Item -ItemType Directory -Force $out | Out-Null
function Log($m) { Write-Host $m; Add-Content "$out\log.txt" $m }

Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class W {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [StructLayout(LayoutKind.Sequential)] public struct R { public int l, t, r, b; }
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int a, out R r, int s);
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each f, IntPtr l);
  static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
  public static R Frame(IntPtr h) { R r; DwmGetWindowAttribute(h, 9, out r, 16); return r; }
  public static int HideConsoles() {
    int n = 0;
    EnumWindows((h, l) => { if (IsWindowVisible(h) && Class(h) == "ConsoleWindowClass") { ShowWindow(h, 6); n++; } return true; }, IntPtr.Zero);
    return n;
  }
  public static IntPtr WindowOf(uint pid) {
    IntPtr best = IntPtr.Zero; long area = 0;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h) && Class(h) != "ConsoleWindowClass") {
        R r; GetWindowRect(h, out r); long a = (long)(r.r - r.l) * (r.b - r.t);
        if (a > area) { area = a; best = h; }
      }
      return true;
    }, IntPtr.Zero);
    return best;
  }
}
'@
[W]::SetProcessDPIAware() | Out-Null

$mails = Join-Path $env:RUNNER_TEMP 'mails'
New-Item -ItemType Directory -Force $mails | Out-Null
Copy-Item '.github\fork\mails\*.msg', '.github\fork\mails\*.eml' $mails
'plain text' | Set-Content (Join-Path $mails 'notes.txt')

$profileDir = Join-Path $env:RUNNER_TEMP 'arke-profile'
New-Item -ItemType Directory -Force "$profileDir\Roaming\Arke", "$profileDir\Local" | Out-Null
$settings = @{ whats_new_auto = $false; keep_running = $false; update_auto = $false; open_folders_in_arke = $false
  welcome_seen = $true; theme = 'light'; show_subject = $true
  window = @{ x = 40; y = 40; width = 1280; height = 480; maximized = $false } }
[IO.File]::WriteAllText("$profileDir\Roaming\Arke\settings.json", ($settings | ConvertTo-Json -Depth 4))
$env:APPDATA = "$profileDir\Roaming"; $env:LOCALAPPDATA = "$profileDir\Local"
$env:ARKE_NO_FOLDER_HANDLER = '1'; $env:ARKE_UNINSTALL_SANDBOX = '1'

$proc = Start-Process (Resolve-Path $Exe) $mails -PassThru
$window = [IntPtr]::Zero
for ($i = 0; $i -lt 120 -and $window -eq [IntPtr]::Zero; $i++) {
  Start-Sleep -Milliseconds 500; $window = [W]::WindowOf([uint32]$proc.Id)
}
if ($window -eq [IntPtr]::Zero) { Log 'no Arke window'; exit 1 }
Start-Sleep 8
Log "consoles minimized: $([W]::HideConsoles())"
[W]::SetForegroundWindow($window) | Out-Null; Start-Sleep 3

$f = [W]::Frame($window)
$bmp = New-Object Drawing.Bitmap ($f.r - $f.l), ($f.b - $f.t); $g = [Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($f.l, $f.t, 0, 0, $bmp.Size); $bmp.Save("$out\subject-column.png"); $g.Dispose(); $bmp.Dispose()
Log "frame $($f.l),$($f.t)-$($f.r),$($f.b)"
Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
Copy-Item "$profileDir\Local\Arke\arke.log" $out -ErrorAction SilentlyContinue
Log 'done'
