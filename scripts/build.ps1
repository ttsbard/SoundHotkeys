# build.ps1 — сборка SoundHotkeys (Tauri 2) под Windows.
#
# Использование:
#   .\scripts\build.ps1                  # релиз по умолчанию (exe + NSIS)
#   .\scripts\build.ps1 -Mode debug      # debug-сборка (без инсталляторов)
#   .\scripts\build.ps1 -Mode release    # полная релиз-сборка
#   .\scripts\build.ps1 -Clean           # очистить target и dist перед сборкой

[CmdletBinding()]
param(
    [ValidateSet('debug', 'release')]
    [string]$Mode = 'release',

    [switch]$Clean,

    [string]$CargoTargetDir,

    [string]$RustBinDir,

    [string]$ConfigFile
)

$ErrorActionPreference = 'Stop'

function Write-Step($msg) { Write-Host "==> $msg" -ForegroundColor Cyan }
function Write-Ok($msg)   { Write-Host "    $msg" -ForegroundColor Green }
function Write-Err($msg)  { Write-Host "    X $msg" -ForegroundColor Red }

$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

function Expand-EnvVars([string]$path) {
    return [regex]::Replace($path, '%([^%]+)%', {
        param($m)
        $envVal = [Environment]::GetEnvironmentVariable($m.Groups[1].Value)
        if ($null -ne $envVal -and $envVal -ne '') { return $envVal }
        return $m.Value
    })
}

function Resolve-Absolute([string]$path) {
    if ([System.IO.Path]::IsPathRooted($path)) {
        return [System.IO.Path]::GetFullPath($path)
    }
    return [System.IO.Path]::GetFullPath([System.IO.Path]::Combine($repoRoot, $path))
}

$cfgPath = if ($ConfigFile) { Resolve-Absolute (Expand-EnvVars $ConfigFile) } else { Join-Path $PSScriptRoot 'build.local.psd1' }
$localConfig = @{}
if (Test-Path $cfgPath -PathType Leaf) {
    $localConfig = Import-PowerShellDataFile -LiteralPath $cfgPath
}

if (-not $CargoTargetDir -and $localConfig.ContainsKey('CargoTargetDir')) {
    $CargoTargetDir = $localConfig['CargoTargetDir']
}
if (-not $RustBinDir -and $localConfig.ContainsKey('RustBinDir')) {
    $RustBinDir = $localConfig['RustBinDir']
}

if ($RustBinDir) {
    $RustBinDir = Resolve-Absolute (Expand-EnvVars $RustBinDir)
    if (-not (Test-Path $RustBinDir -PathType Container)) {
        Write-Err "RustBinDir does not exist: $RustBinDir"
        exit 1
    }
    $norm = $RustBinDir.TrimEnd('\')
    $others = @(($env:PATH -split ';') | Where-Object { $_ -and $_.TrimEnd('\') -ne $norm })
    $env:PATH = (@($RustBinDir) + $others) -join ';'
    Write-Ok "RustBinDir: $RustBinDir"
}

$effectiveTarget = if ($CargoTargetDir) {
    Resolve-Absolute (Expand-EnvVars $CargoTargetDir)
} else {
    Join-Path $repoRoot 'target'
}
$env:CARGO_TARGET_DIR = $effectiveTarget
Write-Ok "CARGO_TARGET_DIR: $effectiveTarget"

$markerFile = Join-Path $effectiveTarget '.ms-build-target'
if ($Clean) {
    Write-Step "Cleaning build artifacts..."
    $distDir = Join-Path $repoRoot 'dist'
    if (Test-Path $distDir) { Remove-Item $distDir -Recurse -Force }
    if (Test-Path $effectiveTarget) {
        $isDefault = ($effectiveTarget -eq (Join-Path $repoRoot 'target'))
        if ($isDefault -or (Test-Path $markerFile -PathType Leaf)) {
            Remove-Item $effectiveTarget -Recurse -Force
        } else {
            Write-Err "Refusing to clean external target without marker $markerFile"
            exit 1
        }
    }
}

New-Item -ItemType Directory -Path $effectiveTarget -Force | Out-Null
if (-not (Test-Path $markerFile)) {
    Set-Content -LiteralPath $markerFile -Value "soundhotkeys" -Encoding ASCII
}

Write-Step "Building frontend (npm run build)..."
& npm run build
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

if ($Mode -eq 'debug') {
    Write-Step "Building debug binary (cargo build -p soundhotkeys)..."
    & cargo build -p soundhotkeys
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $exe = Join-Path $effectiveTarget 'debug\SoundHotkeys.exe'
    Write-Ok "Done: $exe"
} else {
    Write-Step "Building release + NSIS installer (cargo tauri build)..."
    & cargo tauri build
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $exe = Join-Path $effectiveTarget 'release\SoundHotkeys.exe'
    $nsis = Join-Path $effectiveTarget 'release\bundle\nsis'
    Write-Ok "Binary: $exe"
    Write-Ok "NSIS:   $nsis"
}
