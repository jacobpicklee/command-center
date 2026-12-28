# Breaks the running program in every way we can think of and checks that the desktop recovers.
# The screen flickers while it runs. Close command-center first.
#
#   cargo build --release --features crash-test -p command-center
#   tools\live-test.ps1 -Exe target\release\command-center.exe
param(
    [Parameter(Mandatory)] [string] $Exe,
    [string[]] $Cases = @('quit', 'panic', 'kill', 'tree', 'violation', 'stack', 'abort', 'guard', 'hang', 'auto-hide')
)
$ErrorActionPreference = 'Stop'
$known = 'quit', 'panic', 'kill', 'tree', 'violation', 'stack', 'abort', 'guard', 'hang', 'auto-hide'
$Cases = $Cases -split ',' # `pwsh -File` passes a list as one word
$Cases | Where-Object { $_ -notin $known } | ForEach-Object { throw "no such case: $_" }
$Exe = (Resolve-Path $Exe).Path
$data = Join-Path $env:LOCALAPPDATA 'command-center'
$note = Join-Path $data 'guard.restart'
$stateFile = Join-Path $data 'taskbar.state'

Add-Type -TypeDefinition @'
using System; using System.Collections.Generic; using System.Diagnostics; using System.Runtime.InteropServices; using System.Text;
public static class Desk {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int l, t, r, b; }
  [StructLayout(LayoutKind.Sequential)] public struct ABD { public int cb; public IntPtr h; public uint m, e; public RECT rc; public IntPtr lp; }
  [StructLayout(LayoutKind.Sequential)] public struct MI { public int cb; public RECT mon, work; public uint f; }
  delegate bool EnumWin(IntPtr h, IntPtr l);
  delegate bool EnumMon(IntPtr m, IntPtr dc, IntPtr r, IntPtr l);
  [DllImport("user32")] static extern bool EnumWindows(EnumWin f, IntPtr l);
  [DllImport("user32")] static extern bool EnumDisplayMonitors(IntPtr dc, IntPtr c, EnumMon f, IntPtr l);
  [DllImport("user32")] static extern bool GetMonitorInfoW(IntPtr m, ref MI i);
  [DllImport("user32", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("shell32")] static extern IntPtr SHAppBarMessage(uint m, ref ABD d);
  static string Owner(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); try { return Process.GetProcessById((int)p).ProcessName; } catch { return ""; } }
  // Explorer's taskbars only: tray hosts use the same class.
  public static string Bars() {
    int seen = 0, shown = 0;
    EnumWindows((h, l) => { var s = new StringBuilder(64); GetClassNameW(h, s, 64); var c = s.ToString();
      if ((c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd") && Owner(h) == "explorer") { seen++; if (IsWindowVisible(h)) shown++; } return true; }, IntPtr.Zero);
    return shown + "/" + seen;
  }
  public static int State() { var d = new ABD(); d.cb = Marshal.SizeOf(d); return (int)SHAppBarMessage(4, ref d); }
  public static void SetState(int s) { var d = new ABD(); d.cb = Marshal.SizeOf(d); d.lp = (IntPtr)s; SHAppBarMessage(10, ref d); }
  public static string Work() {
    var all = new List<string>();
    EnumDisplayMonitors(IntPtr.Zero, IntPtr.Zero, (m, dc, r, l) => { var i = new MI(); i.cb = Marshal.SizeOf(i); GetMonitorInfoW(m, ref i);
      all.Add(i.work.l + "," + i.work.t + "," + i.work.r + "," + i.work.b); return true; }, IntPtr.Zero);
    return string.Join(" ", all);
  }
}
'@

function Desk { [pscustomobject]@{ Bars = [Desk]::Bars(); State = [Desk]::State(); Work = [Desk]::Work(); File = Test-Path $stateFile } }
function Same($a, $b) { ($a | ConvertTo-Json -Compress) -eq ($b | ConvertTo-Json -Compress) }
function Ours { Get-CimInstance Win32_Process -Filter "Name='$(Split-Path $Exe -Leaf)'" }
function App { Ours | Where-Object { $_.CommandLine -notmatch '--guard' } | Select-Object -First 1 }
function Other($old) { App | Where-Object ProcessId -ne $old }
function Guard { Ours | Where-Object { $_.CommandLine -match '--guard' -and $_.CommandLine -notmatch '--guard start' } | Select-Object -First 1 }

function Wait-Until([scriptblock] $test, [int] $seconds) {
    $end = (Get-Date).AddSeconds($seconds)
    do { if (& $test) { return $true }; Start-Sleep -Milliseconds 100 } while ((Get-Date) -lt $end)
    $false
}

function Start-App([string] $crash = '') {
    $env:CC_CRASH = $crash
    Start-Process $Exe
    $env:CC_CRASH = $null
    if (-not (Wait-Until { (App) -and (Guard) -and [Desk]::Bars().StartsWith('0/') } 10)) { throw 'the program did not start or did not hide the taskbar' }
}

function Stop-App {
    & $Exe --quit | Out-Null
    $null = Wait-Until { -not (Ours) } 10
    Ours | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

$stock = Desk
"before: $($stock | ConvertTo-Json -Compress)"
if ($stock.Bars.StartsWith('0/') -or (Ours)) { throw 'start from a normal desktop, with the program closed' }
$failed = 0
try {
    foreach ($case in $Cases) {
        Remove-Item $note -ErrorAction SilentlyContinue
        $crash = if ($case -in 'panic', 'violation', 'stack', 'abort', 'hang') { $case } else { '' }
        Start-App $crash
        $app = (App).ProcessId
        $watch = [Diagnostics.Stopwatch]::StartNew()
        # Either the program comes back by itself, or the stock desktop does.
        $result = switch ($case) {
            'quit' { & $Exe --quit; Wait-Until { -not (Ours) -and (Same (Desk) $stock) } 10 }
            'panic' { Start-Sleep 7; (App).ProcessId -eq $app -and [Desk]::Bars().StartsWith('0/') }
            # Explorer does this when displays change. The dock must come down to the edge again.
            'auto-hide' {
                Start-Sleep 7
                $work = [Desk]::Work()
                [Desk]::SetState([Desk]::State() -band -bnot 1)
                (Wait-Until { [Desk]::Work() -ne $work } 5) -and
                    (Wait-Until { ([Desk]::State() -band 1) -and [Desk]::Work() -eq $work -and [Desk]::Bars().StartsWith('0/') } 10) -and
                    (App).ProcessId -eq $app
            }
            'guard' {
                $old = (Guard).ProcessId
                Stop-Process -Id $old -Force
                (Wait-Until { (Guard) -and (Guard).ProcessId -ne $old } 5) -and (App).ProcessId -eq $app
            }
            default {
                if ($case -eq 'kill') { Stop-Process -Id $app -Force }
                if ($case -eq 'tree') { taskkill /F /T /PID $app | Out-Null }
                # Its replacement must hide the taskbar again. Crashing once more within five minutes is final.
                $back = Wait-Until { (Other $app) -and [Desk]::Bars().StartsWith('0/') } 45
                if ($back) { Stop-Process -Id (Other $app).ProcessId -Force }
                $back -and (Wait-Until { -not (Ours) -and (Same (Desk) $stock) } 20)
            }
        }
        $ok = $result -contains $true -and $result -notcontains $false
        if (-not $ok) { $failed++ }
        '{0,-10} {1,-5} {2,5:n1} s' -f $case, $(if ($ok) { 'ok' } else { 'FAIL' }), $watch.Elapsed.TotalSeconds
        Stop-App
        if (-not (Wait-Until { Same (Desk) $stock } 10)) {
            $failed++
            "  desktop not back to normal: $(Desk | ConvertTo-Json -Compress)"
            & $Exe --restore
        }
    }
} finally {
    Stop-App
    & $Exe --restore
    Remove-Item $note, (Join-Path $data 'crash-test.done') -ErrorAction SilentlyContinue
}
"after:  $(Desk | ConvertTo-Json -Compress)"
"failed: $failed"
exit $failed
