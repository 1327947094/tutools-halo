#Requires -Version 5.1
# Runs on Windows PowerShell 5.1 and PowerShell 7.x. Output is ASCII only.
<#
.SYNOPSIS
  Verify that the packaging version and channel agree across the repo.

.DESCRIPTION
  Three things must agree before an installer is built:
    1. [workspace.package] version in Cargo.toml
    2. #define AppVersion in installer/tutools-halo.iss
    3. crates/halo-app/assets/distribution.json exists and channel is "website"

  Prints "packaging ok <version>" and exits 0 when they agree, otherwise prints
  "packaging check failed: ..." and exits 1.
#>
[CmdletBinding()]
param(
    [string]$RepoRoot
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# $PSScriptRoot is empty inside param defaults on Windows PowerShell 5.1, so resolve here.
$ScriptDir = $PSScriptRoot
if (-not $ScriptDir) { $ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path }
if (-not $RepoRoot) { $RepoRoot = Split-Path -Parent $ScriptDir }

function Fail([string]$Message) {
    Write-Host "packaging check failed: $Message"
    exit 1
}

$cargoToml = Join-Path $RepoRoot 'Cargo.toml'
$issPath = Join-Path $RepoRoot 'installer/tutools-halo.iss'
$distPath = Join-Path $RepoRoot 'crates/halo-app/assets/distribution.json'

foreach ($path in @($cargoToml, $issPath, $distPath)) {
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        Fail "missing file: $path"
    }
}

# 1. workspace version
$cargoVersion = $null
$inWorkspacePackage = $false
foreach ($line in (Get-Content -LiteralPath $cargoToml)) {
    if ($line -match '^\s*\[(.+?)\]\s*$') {
        $inWorkspacePackage = ($Matches[1].Trim() -eq 'workspace.package')
        continue
    }
    if ($inWorkspacePackage -and $line -match '^\s*version\s*=\s*"([^"]+)"\s*$') {
        $cargoVersion = $Matches[1]
        break
    }
}
if (-not $cargoVersion) {
    Fail "no version found under [workspace.package] in $cargoToml"
}

# 2. installer AppVersion
$issText = Get-Content -LiteralPath $issPath -Raw
if ($issText -notmatch '#define\s+AppVersion\s+"([^"]+)"') {
    Fail "no #define AppVersion in $issPath"
}
$issVersion = $Matches[1]

# 3. distribution channel
$distText = Get-Content -LiteralPath $distPath -Raw
try {
    $dist = $distText | ConvertFrom-Json
}
catch {
    Fail "distribution.json is not valid JSON: $distPath"
}
$channel = [string]$dist.channel
if ($channel -ne 'website') {
    Fail "distribution.json channel is '$channel', expected 'website'"
}

if ($cargoVersion -ne $issVersion) {
    Fail "Cargo.toml version '$cargoVersion' does not match installer AppVersion '$issVersion'"
}

Write-Host "packaging ok $cargoVersion"
exit 0
