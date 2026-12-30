<#
Capture every page at three client sizes with PrintWindow (no DPI virtualisation).
Usage: powershell -ExecutionPolicy Bypass -File scripts/capture-pages.ps1 [-Exe D:\workspace\halo-target\release\halo.exe] [-OutDir docs\ui]
Requires: Windows PowerShell 5.1, System.Drawing.
#>
# Configure via environment (PowerShell 5.1 -File silently fails on some switches):
# HALO_CAPTURE_EXE / HALO_CAPTURE_OUTDIR / HALO_CAPTURE_DATADIR / HALO_CAPTURE_PAGES / HALO_CAPTURE_SIZES.
$Exe = $env:HALO_CAPTURE_EXE
if ([string]::IsNullOrWhiteSpace($Exe)) { $Exe = "D:\workspace\halo-target\release\halo.exe" }
$OutDir = $env:HALO_CAPTURE_OUTDIR
if ([string]::IsNullOrWhiteSpace($OutDir)) { $OutDir = "docs\ui" }
$DataDir = $env:HALO_CAPTURE_DATADIR
if ([string]::IsNullOrWhiteSpace($DataDir)) { $DataDir = "D:\workspace\halo-target\ui-shots" }
$Pages = @("overview", "audio", "lyrics", "screen", "lighting", "settings", "logs")
if (-not [string]::IsNullOrWhiteSpace($env:HALO_CAPTURE_PAGES)) {
    $Pages = $env:HALO_CAPTURE_PAGES.Split(",") | ForEach-Object { $_.Trim() } | Where-Object { $_ -ne "" }
}

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$sizes = @()
if (-not [string]::IsNullOrWhiteSpace($env:HALO_CAPTURE_SIZES)) {
    foreach ($item in $env:HALO_CAPTURE_SIZES.Split(",")) {
        $parts = $item.Trim().Split("x")
        if ($parts.Length -eq 2) { $sizes += @{ W = [int]$parts[0]; H = [int]$parts[1] } }
    }
}
if ($sizes.Count -eq 0) {
    $sizes = @(
        @{ W = 1100; H = 700 },
        @{ W = 1280; H = 820 },
        @{ W = 1440; H = 900 }
    )
}

Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class Win32Cap {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr ctx);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr param);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, System.Text.StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    public delegate bool EnumProc(IntPtr h, IntPtr param);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
    [DllImport("user32.dll")] public static extern IntPtr GetDC(IntPtr h);
    [DllImport("user32.dll")] public static extern int ReleaseDC(IntPtr h, IntPtr dc);
    public const uint SWP_NOMOVE = 0x0002, SWP_NOZORDER = 0x0004, SWP_NOACTIVATE = 0x0010;
}
"@

# DPI aware: otherwise GetClientRect/PrintWindow see virtualized 125% coordinates and crop the window.
[void][Win32Cap]::SetProcessDpiAwarenessContext([IntPtr](-4))  # PER_MONITOR_AWARE_V2

function Find-AppWindow([int]$procId) {
    $found = [IntPtr]::Zero
    $cb = [Win32Cap+EnumProc]{
        param($h, $param)
        $wpid = 0
        [void][Win32Cap]::GetWindowThreadProcessId($h, [ref]$wpid)
        if ($wpid -eq $script:targetPid -and [Win32Cap]::IsWindowVisible($h)) {
            $sb = New-Object System.Text.StringBuilder 256
            [void][Win32Cap]::GetClassName($h, $sb, 256)
            if ($sb.ToString() -ne "ConsoleWindowClass") {
                $r = New-Object Win32Cap+RECT
                [void][Win32Cap]::GetWindowRect($h, [ref]$r)
                if (($r.Right - $r.Left) -gt 300 -and ($r.Bottom - $r.Top) -gt 300) {
                    $script:foundHandle = $h
                    return $false
                }
            }
        }
        return $true
    }
    $script:targetPid = $procId
    $script:foundHandle = [IntPtr]::Zero
    [void][Win32Cap]::EnumWindows($cb, [IntPtr]::Zero)
    return $script:foundHandle.ToInt64()
}

function Wait-MainWindow([System.Diagnostics.Process]$proc, [int]$timeoutMs) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $timeoutMs) {
        $proc.Refresh()
        $h = Find-AppWindow $proc.Id
        if ($h -ne 0) { return $h }
        Start-Sleep -Milliseconds 150
    }
    return 0
}

function Resize-Client([IntPtr]$hwnd, [int]$logicalW, [int]$logicalH) {
    $scale = [Win32Cap]::GetDpiForWindow($hwnd) / 96.0
    if ($scale -le 0) { $scale = 1.0 }
    $w = [int][Math]::Round($logicalW * $scale)
    $h = [int][Math]::Round($logicalH * $scale)
    $wr = New-Object Win32Cap+RECT
    $cr = New-Object Win32Cap+RECT
    [void][Win32Cap]::GetWindowRect($hwnd, [ref]$wr)
    [void][Win32Cap]::GetClientRect($hwnd, [ref]$cr)
    $extraW = ($wr.Right - $wr.Left) - ($cr.Right - $cr.Left)
    $extraH = ($wr.Bottom - $wr.Top) - ($cr.Bottom - $cr.Top)
    [void][Win32Cap]::SetWindowPos($hwnd, [IntPtr]::Zero, 40, 40, $w + $extraW, $h + $extraH,
        [Win32Cap]::SWP_NOZORDER -bor [Win32Cap]::SWP_NOACTIVATE)
    Start-Sleep -Milliseconds 500
    [void][Win32Cap]::GetClientRect($hwnd, [ref]$cr)
    Write-Output ("scale={0} target={1}x{2} actual={3}x{4}" -f $scale, $w, $h, ($cr.Right - $cr.Left), ($cr.Bottom - $cr.Top))
}

function Save-Window([IntPtr]$hwnd, [string]$path) {
    $cr = New-Object Win32Cap+RECT
    [void][Win32Cap]::GetClientRect($hwnd, [ref]$cr)
    $w = $cr.Right - $cr.Left
    $h = $cr.Bottom - $cr.Top
    if ($w -le 0 -or $h -le 0) { throw "client rect empty" }
    $bmp = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    try {
        $ok = [Win32Cap]::PrintWindow($hwnd, $hdc, 2)  # PW_RENDERFULLCONTENT
    } finally {
        $g.ReleaseHdc($hdc)
        $g.Dispose()
    }
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $script:lastW = $w; $script:lastH = $h
    $bmp.Dispose()
    if (-not $ok) { Write-Warning "PrintWindow returned false for $path" }
}

$exePath = (Resolve-Path $Exe).Path
if (-not (Test-Path $OutDir)) { New-Item -ItemType Directory -Path $OutDir | Out-Null }
if (-not (Test-Path $DataDir)) { New-Item -ItemType Directory -Path $DataDir | Out-Null }
$outDirFull = (Resolve-Path $OutDir).Path
$dataDirFull = (Resolve-Path $DataDir).Path

foreach ($page in $Pages) {
    foreach ($size in $sizes) {
        $out = Join-Path $outDirFull ("{0}-{1}.png" -f $page, $size.W)
        $stdoutLog = Join-Path $dataDirFull ("capture-{0}-{1}.out.txt" -f $page, $size.W)
        $stderrLog = Join-Path $dataDirFull ("capture-{0}-{1}.err.txt" -f $page, $size.W)
        # Redirect child output: otherwise the GUI inherits the host pipe and the caller waits for EOF.
        # Data dir contains a space ("new app"); quote it ourselves, Start-Process does not escape.
        $quotedDataDir = '"' + $dataDirFull + '"'
        $argList = @("--page", $page, "--data-dir", $quotedDataDir)
        try { $proc = Start-Process -FilePath $exePath -ArgumentList $argList -RedirectStandardOutput $stdoutLog -RedirectStandardError $stderrLog -PassThru } catch { Write-Output ("start failed: " + $_.ToString()); throw }
        try {
            $hwndRaw = Wait-MainWindow $proc 15000
            if ($hwndRaw -eq 0) { throw "no main window for $page" }
            $hwnd = [IntPtr]$hwndRaw
            Start-Sleep -Milliseconds 6000   # autoconnect + first frames settle (real data dir)
            [void][Win32Cap]::ShowWindow($hwnd, 9)  # SW_RESTORE: PrintWindow needs a visible window
            Resize-Client $hwnd $size.W $size.H
            [void][Win32Cap]::SetForegroundWindow($hwnd)
            Start-Sleep -Milliseconds 900
            Save-Window $hwnd $out
            Write-Output ("saved {0} {1}x{2}" -f $out, $script:lastW, $script:lastH)
        } finally {
            if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
            $proc.WaitForExit(5000) | Out-Null
        }
    }
}
