#Requires -Version 5.1
# Runs on Windows PowerShell 5.1 and PowerShell 7.x. Output is ASCII only.
<#
.SYNOPSIS
  Static checks for installer/tutools-halo.iss (no Inno Setup required).

.DESCRIPTION
  Verifies required [Setup] directives, the asset entries in [Files], that every
  Source path exists, and that no online update / telemetry strings leaked into
  the script. The release exe (release/halo.exe) is only a warning unless
  -RequireExe is passed, because the workspace does not always have a release build.

  Prints "installer check ok" and exits 0 when everything passes, otherwise
  prints "installer check failed: ..." and exits 1.
#>
[CmdletBinding()]
param(
    [string]$RepoRoot,
    [switch]$RequireExe
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# $PSScriptRoot is empty inside param defaults on Windows PowerShell 5.1, so resolve here.
$ScriptDir = $PSScriptRoot
if (-not $ScriptDir) { $ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path }
if (-not $RepoRoot) { $RepoRoot = Split-Path -Parent $ScriptDir }

$failures = New-Object System.Collections.Generic.List[string]
$warnings = New-Object System.Collections.Generic.List[string]

function Fail([string]$Message) {
    $script:failures.Add($Message)
}

$issPath = Join-Path $RepoRoot 'installer/tutools-halo.iss'
if (-not (Test-Path -LiteralPath $issPath -PathType Leaf)) {
    Write-Host "installer check failed: missing file: $issPath"
    exit 1
}
$issDir = Split-Path -Parent $issPath
$text = Get-Content -LiteralPath $issPath -Raw

# Expand #define values so [Files] checks can see plain paths.
$flat = $text
foreach ($define in [regex]::Matches($text, '(?m)^#define\s+(\w+)\s+"([^"]*)"')) {
    $flat = $flat.Replace('{#' + $define.Groups[1].Value + '}', $define.Groups[2].Value)
}

# 1. required [Setup] directives
$requiredSetup = @(
    'AppName',
    'AppVersion',
    'DefaultDirName',
    'DefaultGroupName',
    'OutputBaseFilename',
    'SetupIconFile',
    'UninstallDisplayIcon'
)
foreach ($key in $requiredSetup) {
    if ($flat -notmatch "(?m)^$key\s*=\s*\S") {
        Fail "[Setup] missing $key="
    }
}
foreach ($pair in @(
    @('Compression', 'lzma2'),
    @('SolidCompression', 'yes'),
    @('WizardStyle', 'modern'),
    @('ArchitecturesInstallIn64BitMode', 'x64compatible')
)) {
    $key = $pair[0]
    $value = $pair[1]
    if ($flat -notmatch "(?m)^$key\s*=\s*$value\s*$") {
        Fail "[Setup] $key must be $value"
    }
}

# 2. [Files] must ship the exe and the three runtime assets
$expectedSources = @(
    'D:\workspace\halo-target\release\halo.exe',
    'crates\halo-app\assets\scene-preview-index-a160.json',
    'crates\halo-app\assets\distribution.json',
    'crates\halo-app\assets\icons\icon.ico'
)
foreach ($expected in $expectedSources) {
    if ($flat -notmatch [regex]::Escape($expected)) {
        Fail "[Files] missing source $expected"
    }
}
foreach ($dest in @('{app}\assets', '{app}\assets\icons')) {
    if ($flat -notmatch [regex]::Escape('DestDir: "' + $dest + '"')) {
        Fail "[Files] missing DestDir: $dest"
    }
}

# 3. every Source must exist on disk (relative to the .iss folder, as Inno does)
$sourceMatches = [regex]::Matches($flat, '(?m)^Source:\s*"([^"]+)"')
if ($sourceMatches.Count -eq 0) {
    Fail "[Files] has no Source entries"
}
foreach ($match in $sourceMatches) {
    $relative = $match.Groups[1].Value
    $full = if ([IO.Path]::IsPathRooted($relative)) { $relative } else { Join-Path $issDir $relative }
    if (Test-Path -LiteralPath $full -PathType Leaf) {
        Write-Host "source ok: $relative"
        continue
    }
    if ($relative -eq 'D:\workspace\halo-target\release\halo.exe' -and -not $RequireExe) {
        $warnings.Add("release exe not built yet: $relative (pass -RequireExe to make this fatal)")
        Write-Host "source skip: $relative (not built)"
        continue
    }
    Fail "Source does not exist: $relative"
}

# 4. red line strings
$forbidden = @(
    'update.xinshentu.top',
    'service-config',
    'api/v1/',
    'self_update',
    'install_reporting'
)
foreach ($needle in $forbidden) {
    if ($text -notmatch [regex]::Escape($needle)) {
        Write-Host "red line clear: $needle"
    }
    else {
        Fail "forbidden string in installer script: $needle"
    }
}

# 5. user data may only be deleted from [Code] after a prompt that defaults to No
$codeIndex = $text.IndexOf('[Code]')
if ($codeIndex -lt 0) {
    Fail "missing [Code] section"
}
else {
    $code = $text.Substring($codeIndex)
    if ($code -notmatch "ExpandConstant\('\{localappdata\}\\Tutools-Halo'\)") {
        Fail "[Code] does not prompt for the localappdata user data folder"
    }
    if ($code -notmatch 'MB_DEFBUTTON2') {
        Fail "[Code] delete prompt must default to No (MB_DEFBUTTON2)"
    }
    $uninstallDeleteIndex = $text.IndexOf('[UninstallDelete]')
    if ($uninstallDeleteIndex -ge 0) {
        $uninstallDelete = $text.Substring($uninstallDeleteIndex, $codeIndex - $uninstallDeleteIndex)
        if ($uninstallDelete -match 'localappdata') {
            Fail "[UninstallDelete] must not delete the user data folder"
        }
    }
}

foreach ($warning in $warnings) {
    Write-Host "warning: $warning"
}
if ($failures.Count -gt 0) {
    foreach ($failure in $failures) {
        Write-Host "installer check failed: $failure"
    }
    exit 1
}
Write-Host "installer check ok"
exit 0
