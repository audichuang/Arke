# Fork only: opens a built Arke on a folder with two sample archives (made here, and the core
# AES fixture; no real files) and saves screenshots of the archive viewer to shots/: browsing a
# zip, opening a file from it (checked to land read-only in %TEMP% and to go when the window
# closes), the password bar of a protected one, and a wrong password, in Traditional Chinese.
# Keys go in with SendKeys, so the list's Enter opens what a double click would.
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
  [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
  public static IntPtr Other(uint pid, IntPtr not) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && h != not && IsWindowVisible(h) && Class(h) != "ConsoleWindowClass") found = h;
      return true;
    }, IntPtr.Zero);
    return found;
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

function Shot($window, $name) {
  $f = [W]::Frame($window)
  $bmp = New-Object Drawing.Bitmap ($f.r - $f.l), ($f.b - $f.t); $g = [Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($f.l, $f.t, 0, 0, $bmp.Size); $bmp.Save("$out\$name.png"); $g.Dispose(); $bmp.Dispose()
  Log "$name frame $($f.l),$($f.t)-$($f.r),$($f.b)"
}
function Viewer($main) {
  for ($i = 0; $i -lt 60; $i++) {
    Start-Sleep -Milliseconds 500
    $v = [W]::Other([uint32]$proc.Id, $main)
    if ($v -ne [IntPtr]::Zero) { Start-Sleep 3; return $v }
  }
  Log 'no viewer window'; exit 1
}
$keys = New-Object -ComObject WScript.Shell

$work = Join-Path $env:RUNNER_TEMP 'archives'
$src = Join-Path $env:RUNNER_TEMP 'archive-src'
New-Item -ItemType Directory -Force $work, "$src\Reports\2026", "$src\Photos" | Out-Null
'quarterly figures' | Set-Content "$src\Reports\2026\summary.txt"
'draft' | Set-Content "$src\Reports\notes.md"
'readme' | Set-Content "$src\README.txt"
[IO.File]::WriteAllBytes("$src\Photos\beach.jpg", [byte[]](1..2048 | ForEach-Object { $_ % 256 }))
[IO.File]::WriteAllBytes("$src\budget.xlsx", [byte[]](1..4096 | ForEach-Object { $_ % 251 }))
Compress-Archive -Path "$src\*" -DestinationPath "$work\sample.zip"
Copy-Item 'crates\core\src\archive\tests\fixtures\aes.zip' "$work\secret.zip"

$profileDir = Join-Path $env:RUNNER_TEMP 'arke-profile-viewer'
New-Item -ItemType Directory -Force "$profileDir\Roaming\Arke", "$profileDir\Local" | Out-Null
$settings = @{ whats_new_auto = $false; keep_running = $false; update_auto = $false; open_folders_in_arke = $false
  welcome_seen = $true; theme = 'light'; language = 'zh_tw'
  window = @{ x = 40; y = 40; width = 1000; height = 600; maximized = $false } }
[IO.File]::WriteAllText("$profileDir\Roaming\Arke\settings.json", ($settings | ConvertTo-Json -Depth 4))
# A rule that matches secret.zip but whose password doesn't open it, so the bar says so.
[IO.File]::WriteAllText("$profileDir\Roaming\Arke\archive_passwords.txt", "[Sample rule]`nmatch = ^secret\.zip$`npassword = not-it`n")
$env:APPDATA = "$profileDir\Roaming"; $env:LOCALAPPDATA = "$profileDir\Local"
$env:ARKE_NO_FOLDER_HANDLER = '1'; $env:ARKE_UNINSTALL_SANDBOX = '1'

$proc = Start-Process (Resolve-Path $Exe) $work -PassThru
$main = [IntPtr]::Zero
for ($i = 0; $i -lt 120 -and $main -eq [IntPtr]::Zero; $i++) {
  Start-Sleep -Milliseconds 500; $main = [W]::WindowOf([uint32]$proc.Id)
}
if ($main -eq [IntPtr]::Zero) { Log 'no Arke window'; exit 1 }
Start-Sleep 8
Log "consoles minimized: $([W]::HideConsoles())"
[W]::SetForegroundWindow($main) | Out-Null; Start-Sleep 2

# sample.zip is first in the list.
$keys.SendKeys('{HOME}'); Start-Sleep 1; $keys.SendKeys('{ENTER}')
$viewer = Viewer $main
Shot $viewer 'archive-viewer'
# Into Photos, so the way up and the path show too.
$keys.SendKeys('{ENTER}'); Start-Sleep 2
Shot $viewer 'archive-viewer-folder'
# Back up, and open README.txt (the last row) with its app.
$keys.SendKeys('{BACKSPACE}'); Start-Sleep 1; $keys.SendKeys('{END}'); Start-Sleep 1; $keys.SendKeys('{ENTER}')
Start-Sleep 4
$scratchRoot = Join-Path $env:TEMP 'Arke archive view'
$readme = @(Get-ChildItem $scratchRoot -Recurse -Filter 'README.txt' -ErrorAction SilentlyContinue)
if ($readme.Count -ne 1) { Log "README.txt not extracted: $($readme.Count)"; exit 1 }
Log "opened $($readme[0].FullName) read-only=$($readme[0].IsReadOnly) bytes=$($readme[0].Length)"
if (-not $readme[0].IsReadOnly) { Log 'not read-only'; exit 1 }
Log "notepad running: $(@(Get-Process notepad -ErrorAction SilentlyContinue).Count)"
[W]::SetForegroundWindow($viewer) | Out-Null; Start-Sleep 1
Shot $viewer 'archive-viewer-opened'
$keys.SendKeys('{ESC}'); Start-Sleep 3
if ([W]::IsWindow($viewer)) { Log 'Esc did not close the viewer'; exit 1 }
$left = @(Get-ChildItem $scratchRoot -Recurse -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($scratchRoot.Length) })
Log "left after closing sample.zip (README.txt still open in Notepad): $($left -join ', ')"
# Whatever an app still held goes at the next viewer's sweep, once a minute has passed.
Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep 62

[W]::SetForegroundWindow($main) | Out-Null; Start-Sleep 1
$keys.SendKeys('{END}'); Start-Sleep 1; $keys.SendKeys('{ENTER}')
$viewer = Viewer $main
$now = @(Get-ChildItem $scratchRoot -ErrorAction SilentlyContinue).Count
Log "scratch folders with secret.zip's viewer open: $now"
if ($now -ne 1) { Log 'the earlier folder was not swept'; exit 1 }
Shot $viewer 'archive-viewer-password'
$keys.SendKeys('nope{ENTER}'); Start-Sleep 3
Shot $viewer 'archive-viewer-wrong'
$keys.SendKeys('secret{ENTER}'); Start-Sleep 3
Shot $viewer 'archive-viewer-unlocked'
$keys.SendKeys('{ESC}'); Start-Sleep 3
$left = @(Get-ChildItem $scratchRoot -ErrorAction SilentlyContinue).Count
Log "scratch folders left after closing secret.zip: $left"
if ($left -ne 0) { exit 1 }

Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
Copy-Item "$profileDir\Local\Arke\arke.log" "$out\arke-viewer.log" -ErrorAction SilentlyContinue
Log 'viewer done'
