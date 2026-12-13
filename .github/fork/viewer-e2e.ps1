# Fork only: the archive viewer the way a user meets it, on generated archives (synthetic names, no
# real files), with Arke in dark mode. Each step is driven with the real mouse (a double click on
# the row the screen reader reports) and checked through UI Automation and the file system, with
# a screenshot and timings in shots/e2e-log.txt:
#   rule.zip / rule.7z   a rules password opens them: the list shows at once, no password bar
#   many.zip             70,001 entries
#   deep.zip             30 folders deep
#   names.zip / big5.zip Chinese names (UTF-8, and Big5 as old Windows tools wrote them)
#   huge.zip             one 3 GiB file: its size, and closing the window while it is extracted
#   X and Close          the real mouse on each after a file was opened: nothing left behind
#   locked file          an app holding an opened file when the window closes, swept later
param([Parameter(Mandatory)] [string] $Exe)
$ErrorActionPreference = 'Stop'
$out = Join-Path $PWD 'shots'
New-Item -ItemType Directory -Force $out | Out-Null
function Log($m) { Write-Host $m; Add-Content "$out\e2e-log.txt" $m -Encoding UTF8 }
$failed = @()
function Check($ok, $what) { if ($ok) { Log "  ok: $what" } else { Log "  FAILED: $what"; $script:failed += $what } }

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
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.IO.Compression, System.IO.Compression.FileSystem
Add-Type -ReferencedAssemblies System.IO.Compression, System.IO.Compression.FileSystem @'
using System; using System.IO; using System.IO.Compression; using System.Text; using System.Runtime.InteropServices;
public static class M {
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  public static void Click(int x, int y) {
    SetCursorPos(x, y); System.Threading.Thread.Sleep(150);
    mouse_event(2, 0, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(60); mouse_event(4, 0, 0, 0, UIntPtr.Zero);
  }
  public static void DoubleClick(int x, int y) {
    SetCursorPos(x, y); System.Threading.Thread.Sleep(80);
    for (int i = 0; i < 2; i++) { mouse_event(2, 0, 0, 0, UIntPtr.Zero); mouse_event(4, 0, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(60); }
  }
}
public static class Z {
  static void Add(ZipArchive z, string name, string text) {
    using (var w = new StreamWriter(z.CreateEntry(name, CompressionLevel.Fastest).Open())) w.Write(text);
  }
  public static void Many(string path, int n) {
    using (var z = ZipFile.Open(path, ZipArchiveMode.Create)) {
      for (int i = 0; i < n; i++) Add(z, string.Format("group{0:D3}/item{1:D5}.txt", i % 200, i), "x");
      Add(z, "zz-last/last.txt", "the last one");
    }
  }
  public static void Deep(string path, int depth) {
    var sb = new StringBuilder();
    for (int i = 1; i <= depth; i++) sb.AppendFormat("level{0:D2}/", i);
    using (var z = ZipFile.Open(path, ZipArchiveMode.Create)) { Add(z, sb + "bottom.txt", "deep down"); Add(z, "top.txt", "top"); }
  }
  // \u5831\u544a = report, \u5b63\u5ea6 = quarter, \u7167\u7247 = photos, \u6e2c\u8a66 = test
  public static void Names(string path) {
    using (var z = ZipFile.Open(path, ZipArchiveMode.Create, Encoding.UTF8)) {
      Add(z, "\u5831\u544a/\u5b63\u5ea6\u5831\u544a.txt", "q");
      Add(z, "\u7167\u7247/\u6e2c\u8a66 (1).txt", "p");
      Add(z, "a name with spaces and 'quotes'.txt", "s");
    }
  }
  // Big5, no UTF-8 flag: \u8a31\u529f\u84cb each end in 0x5C, a backslash's byte.
  public static void Big5(string path) {
    using (var z = ZipFile.Open(path, ZipArchiveMode.Create, Encoding.GetEncoding(950))) {
      Add(z, "\u8a31", "one"); Add(z, "\u8a31\u529f\u84cb.txt", "three"); Add(z, "plain.txt", "ascii");
    }
  }
}
'@
[W]::SetProcessDPIAware() | Out-Null
$UIA = [Windows.Automation.AutomationElement]
$TS = [Windows.Automation.TreeScope]
$CT = [Windows.Automation.ControlType]
function Items($hwnd) {
  $root = $UIA::FromHandle($hwnd)
  $cond = New-Object Windows.Automation.PropertyCondition($UIA::ControlTypeProperty, $CT::ListItem)
  @($root.FindAll($TS::Descendants, $cond))
}
function HasEdit($hwnd) {
  $root = $UIA::FromHandle($hwnd)
  $cond = New-Object Windows.Automation.PropertyCondition($UIA::ControlTypeProperty, $CT::Edit)
  $null -ne $root.FindFirst($TS::Descendants, $cond)
}
function ItemNames($hwnd) { Items $hwnd | ForEach-Object { $_.Current.Name } }
# Double-clicks the main window's row whose name starts with $name, with the real mouse.
function Open($name) {
  [W]::SetForegroundWindow($main) | Out-Null; Start-Sleep -Milliseconds 500
  $row = Items $main | Where-Object { $_.Current.Name -like "$name*" } | Select-Object -First 1
  if ($null -eq $row) { Log "no row $name in: $((ItemNames $main) -join ' | ')"; exit 1 }
  $r = $row.Current.BoundingRectangle
  [M]::DoubleClick([int]($r.X + 40), [int]($r.Y + $r.Height / 2))
  $script:clicked = [Diagnostics.Stopwatch]::StartNew()
  for ($i = 0; $i -lt 200; $i++) {
    Start-Sleep -Milliseconds 100
    $v = [W]::Other([uint32]$proc.Id, $main)
    if ($v -ne [IntPtr]::Zero) { return $v }
  }
  Log "no viewer window for $name"; exit 1
}
# Waits until the viewer lists rows; returns the seconds since the click.
function Listed($viewer, $max = 60) {
  for ($i = 0; $i -lt $max * 10; $i++) {
    if ((Items $viewer).Count -gt 0) { return [math]::Round($script:clicked.Elapsed.TotalSeconds, 2) }
    Start-Sleep -Milliseconds 100
  }
  return -1
}
function Close($viewer) {
  [W]::SetForegroundWindow($viewer) | Out-Null; Start-Sleep -Milliseconds 300
  $keys.SendKeys('{ESC}')
  for ($i = 0; $i -lt 50 -and [W]::IsWindow($viewer); $i++) { Start-Sleep -Milliseconds 100 }
  Check (-not [W]::IsWindow($viewer)) 'Esc closes the viewer'
}
function Keys($viewer, $k, $wait = 600) {
  [W]::SetForegroundWindow($viewer) | Out-Null; Start-Sleep -Milliseconds 200
  $keys.SendKeys($k); Start-Sleep -Milliseconds $wait
}
$keys = New-Object -ComObject WScript.Shell

$work = Join-Path $env:RUNNER_TEMP 'archives-e2e'
$src = Join-Path $env:RUNNER_TEMP 'archive-e2e-src'
New-Item -ItemType Directory -Force $work, "$src\Docs" | Out-Null
'first' | Set-Content "$src\Docs\first.txt"
'second' | Set-Content "$src\second.txt"
$made = [Diagnostics.Stopwatch]::StartNew()
Compress-Archive -Path "$src\*" -DestinationPath "$work\rule.zip"
# Compress-Archive has no password: the AES fixture (password "secret") stands in for rule.zip.
Copy-Item 'crates\core\src\archive\tests\fixtures\aes.zip' "$work\rule.zip" -Force
[Z]::Many("$work\many.zip", 70000)
[Z]::Deep("$work\deep.zip", 30)
[Z]::Names("$work\names.zip")
[Z]::Big5("$work\big5.zip")
$sevenZip = 'C:\Program Files\7-Zip\7z.exe'
$have7z = Test-Path $sevenZip
if ($have7z) {
  & $sevenZip a -t7z -mhe=on -psecret "$work\rule.7z" "$src\*" | Out-Null
  fsutil file createnew "$src\huge.bin" 3221225472 | Out-Null
  & $sevenZip a -tzip -mx1 "$work\huge.zip" "$src\huge.bin" | Out-Null
  Remove-Item "$src\huge.bin"
} else { Log '7-Zip not on the runner: rule.7z and huge.zip skipped' }
Log "archives made in $([math]::Round($made.Elapsed.TotalSeconds, 1)) s: $((Get-ChildItem $work | ForEach-Object { '{0} {1:N0} B' -f $_.Name, $_.Length }) -join ', ')"

$profileDir = Join-Path $env:RUNNER_TEMP 'arke-profile-e2e'
New-Item -ItemType Directory -Force "$profileDir\Roaming\Arke", "$profileDir\Local" | Out-Null
$settings = @{ whats_new_auto = $false; keep_running = $false; update_auto = $false; open_folders_in_arke = $false
  welcome_seen = $true; theme = 'dark'; language = 'zh_tw'
  window = @{ x = 40; y = 40; width = 1000; height = 700; maximized = $false } }
[IO.File]::WriteAllText("$profileDir\Roaming\Arke\settings.json", ($settings | ConvertTo-Json -Depth 4))
# Two rules match: the first one's password is wrong, the second one's opens them.
[IO.File]::WriteAllText("$profileDir\Roaming\Arke\archive_passwords.txt",
  "[Old password]`nmatch = ^rule\.(zip|7z)$`npassword = not-it`n`n[Sample rule]`nmatch = ^rule\.(zip|7z)$`npassword = secret`n")
$env:APPDATA = "$profileDir\Roaming"; $env:LOCALAPPDATA = "$profileDir\Local"
$env:ARKE_NO_FOLDER_HANDLER = '1'; $env:ARKE_UNINSTALL_SANDBOX = '1'
$scratchRoot = Join-Path $env:TEMP 'Arke archive view'
Remove-Item $scratchRoot -Recurse -Force -ErrorAction SilentlyContinue

$proc = Start-Process (Resolve-Path $Exe) $work -PassThru
$main = [IntPtr]::Zero
for ($i = 0; $i -lt 120 -and $main -eq [IntPtr]::Zero; $i++) {
  Start-Sleep -Milliseconds 500; $main = [W]::WindowOf([uint32]$proc.Id)
}
if ($main -eq [IntPtr]::Zero) { Log 'no Arke window'; exit 1 }
Start-Sleep 8
[W]::HideConsoles() | Out-Null
Log "main window rows: $((ItemNames $main) -join ' | ')"

Log 'rule.zip: the second rule opens it'
$v = Open 'rule.zip'
$t = Listed $v
Check ($t -ge 0) "listed in $t s"
Check (-not (HasEdit $v)) 'no password field'
Log "  rows: $((ItemNames $v) -join ' | ')"
Shot $v 'e2e-rule-zip'
Close $v

if ($have7z) {
  Log 'rule.7z (names encrypted too): the second rule opens it'
  $v = Open 'rule.7z'
  $t = Listed $v
  Check ($t -ge 0) "listed in $t s"
  Check (-not (HasEdit $v)) 'no password field'
  Log "  rows: $((ItemNames $v) -join ' | ')"
  Shot $v 'e2e-rule-7z'
  Keys $v '{HOME}{ENTER}' 1500
  Log "  in Docs: $((ItemNames $v) -join ' | ')"
  Close $v
}

Log 'many.zip: 70,001 entries'
$v = Open 'many.zip'
$t = Listed $v 120
Check ($t -ge 0 -and $t -lt 60) "listed in $t s"
Shot $v 'e2e-many'
$sw = [Diagnostics.Stopwatch]::StartNew()
Keys $v '{END}' 300
$endRows = ItemNames $v
Log "  End: last rows $(($endRows | Select-Object -Last 2) -join ' | ')"
Keys $v '{HOME}{ENTER}' 200
for ($i = 0; $i -lt 100 -and ((ItemNames $v) -join '') -notlike '*item*'; $i++) { Start-Sleep -Milliseconds 100 }
Log "  into a folder of 350 in $([math]::Round($sw.Elapsed.TotalSeconds, 2)) s (includes the End step)"
Keys $v '{END}' 400
Shot $v 'e2e-many-folder'
Keys $v '{BACKSPACE}{END}{ENTER}' 1500
Keys $v '{HOME}{ENTER}' 3000
$last = @(Get-ChildItem $scratchRoot -Recurse -Filter 'last.txt' -ErrorAction SilentlyContinue)
Check ($last.Count -eq 1) 'the last entry of 70,001 opens'
Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Close $v

Log 'deep.zip: 30 folders deep'
$v = Open 'deep.zip'
[void](Listed $v)
for ($i = 0; $i -lt 30; $i++) { Keys $v '{HOME}{ENTER}' 250 }
$rows = ItemNames $v
Check (($rows -join '') -like '*bottom.txt*') "at the bottom: $($rows -join ' | ')"
Shot $v 'e2e-deep'
for ($i = 0; $i -lt 30; $i++) { Keys $v '{BACKSPACE}' 150 }
$rows = ItemNames $v
Check (($rows -join '') -like '*top.txt*') "back at the top: $($rows -join ' | ')"
Close $v

Log 'names.zip: Chinese names (UTF-8)'
$v = Open 'names.zip'
[void](Listed $v)
Log "  rows: $((ItemNames $v) -join ' | ')"
Shot $v 'e2e-names'
Keys $v '{HOME}{ENTER}' 1000
Log "  in the first folder: $((ItemNames $v) -join ' | ')"
Shot $v 'e2e-names-folder'
Close $v

Log 'big5.zip: Big5 names (the runner reads them as code page 1252, so they show garbled)'
$v = Open 'big5.zip'
[void](Listed $v)
$rows = @(ItemNames $v)
Log "  rows: $($rows -join ' | ')"
Shot $v 'e2e-big5'
Close $v

if ($have7z) {
  Log 'huge.zip: one 3 GiB file'
  $v = Open 'huge.zip'
  $t = Listed $v
  Check ($t -ge 0) "listed in $t s"
  Log "  rows: $((ItemNames $v) -join ' | ')"
  Shot $v 'e2e-huge'
  $before = @(Get-Process | Select-Object -ExpandProperty Id)
  Keys $v '{HOME}{ENTER}' 1000
  # Closed while it is written, not before it starts nor after it ends.
  $part = @(Get-ChildItem $scratchRoot -Recurse -Filter 'huge.bin' -ErrorAction SilentlyContinue)
  Check ($part.Count -eq 1) 'huge.bin is being written when the window closes'
  $opening = @(Items $v | Where-Object { $_.Current.Name -like '*huge.bin*' }).Count
  if ($part.Count) { Log ("  written after 1 s: {0:N0} MB (as reported)" -f ($part[0].Length / 1MB)) }
  Check (@(Get-Process OpenWith -ErrorAction SilentlyContinue).Count -eq 0) 'not finished yet (no app asked to open it)'
  Shot $v 'e2e-huge-opening'
  Close $v
  $gone = $false
  for ($i = 0; $i -lt 100 -and -not $gone; $i++) {
    Start-Sleep -Milliseconds 100
    $gone = @(Get-ChildItem $scratchRoot -Force -ErrorAction SilentlyContinue).Count -eq 0
  }
  Check $gone "closing mid-extraction leaves nothing (after $([math]::Round($i / 10, 1)) s)"
  Start-Sleep 3
  $new = @(Get-Process | Where-Object { $before -notcontains $_.Id } | Select-Object -ExpandProperty ProcessName)
  Log "  processes started since: $($new -join ', ')"
  Check (-not ($new -contains 'OpenWith')) 'no app asked to open the half-written file'
}

# The real mouse on the title bar's X (Windows handles that click) and on the Close button,
# each after a file was opened: the window goes and takes its scratch folder along.
foreach ($way in 'X', 'Close') {
  Log "closed with $way after opening a file"
  $v = Open 'names.zip'
  [void](Listed $v)
  Keys $v '{END}{ENTER}' 3000
  Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
  Start-Sleep 1
  $came = @(Get-ChildItem $scratchRoot -Recurse -File -Force -ErrorAction SilentlyContinue)
  Check (@($came | Where-Object { $_.Name -like '*.txt' }).Count -eq 1) "the file came out ($(($came | ForEach-Object { $_.Name }) -join ', '))"
  $f = [W]::Frame($v)
  $cond = New-Object Windows.Automation.PropertyCondition($UIA::ControlTypeProperty, $CT::Button)
  $buttons = @($UIA::FromHandle($v).FindAll($TS::Descendants, $cond) | ForEach-Object { $_.Current.BoundingRectangle })
  $band = if ($way -eq 'X') { $buttons | Where-Object { $_.Y -lt $f.t + 80 } } else { $buttons | Where-Object { $_.Y -gt $f.b - 100 } }
  $b = $band | Sort-Object { $_.X } | Select-Object -Last 1
  if ($null -eq $b) { Check $false "no $way button found"; continue }
  [W]::SetForegroundWindow($v) | Out-Null; Start-Sleep -Milliseconds 300
  [M]::Click([int]($b.X + $b.Width / 2), [int]($b.Y + $b.Height / 2))
  for ($i = 0; $i -lt 50 -and [W]::IsWindow($v); $i++) { Start-Sleep -Milliseconds 100 }
  Check (-not [W]::IsWindow($v)) "$way closes the viewer"
  $gone = $false
  for ($i = 0; $i -lt 30 -and -not $gone; $i++) {
    Start-Sleep -Milliseconds 100
    $gone = @(Get-ChildItem $scratchRoot -Force -ErrorAction SilentlyContinue).Count -eq 0
  }
  Check $gone "$way leaves nothing behind (after $([math]::Round($i / 10, 1)) s)"
}

Log 'locked file: an app holds an opened file when the window closes'
$v = Open 'names.zip'
[void](Listed $v)
Keys $v '{END}{ENTER}' 3000
$f = @(Get-ChildItem $scratchRoot -Recurse -Filter '*.txt' -ErrorAction SilentlyContinue)
Check ($f.Count -eq 1) 'the file came out'
Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
$lock = [IO.File]::Open($f[0].FullName, 'Open', 'Read', 'None')
Close $v
Start-Sleep 2
Check (Test-Path $f[0].FullName) 'a held file stays while held'
$lock.Dispose()
Get-ChildItem $scratchRoot -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.LastWriteTime = (Get-Date).AddMinutes(-5) }
$v = Open 'rule.zip'
[void](Listed $v)
$left = @(Get-ChildItem $scratchRoot -Force -ErrorAction SilentlyContinue).Count
Check ($left -eq 1) "the next viewer swept it ($left folder: its own)"
Close $v
Start-Sleep 1
Check (@(Get-ChildItem $scratchRoot -Force -ErrorAction SilentlyContinue).Count -eq 0) 'nothing left at the end'

Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
Copy-Item "$profileDir\Local\Arke\arke.log" "$out\arke-e2e.log" -ErrorAction SilentlyContinue
if ($failed.Count) { Log "e2e FAILED: $($failed -join '; ')"; exit 1 }
Log 'e2e done'
