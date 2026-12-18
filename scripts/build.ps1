# build.ps1 — сборка SoundHotkeys (Tauri 2) под Windows.
#
# Использование:
#   .\scripts\build.ps1                  # релиз по умолчанию (exe + NSIS)
#   .\scripts\build.ps1 -Mode debug      # debug-сборка (без инсталляторов)
#   .\scripts\build.ps1 -Mode release    # полная релиз-сборка
#   .\scripts\build.ps1 -Clean           # очистить target и dist перед сборкой
#
# Подписанные updater-артефакты (роадмап 09):
#   .\scripts\build.ps1 -UpdaterArtifacts  # + NSIS-инсталлятор и *.sig для Tauri Updater
#   Требует TAURI_SIGNING_PRIVATE_KEY (приватный ключ подписи) и
#   TAURI_UPDATER_PUBLIC_KEY (публичный ключ) в окружении; пароль ключа —
#   TAURI_SIGNING_PRIVATE_KEY_PASSWORD (может быть пустым).

[CmdletBinding()]
param(
    [ValidateSet('debug', 'release')]
    [string]$Mode = 'release',

    [switch]$Clean,

    [string]$CargoTargetDir,

    [string]$RustBinDir,

    [string]$ConfigFile,

    # Подписанные updater-артефакты (*.sig) для Tauri Updater (роадмап 09):
    # включает bundle.createUpdaterArtifacts и plugins.updater.pubkey на время
    # релиз-сборки. Требует TAURI_SIGNING_PRIVATE_KEY и TAURI_UPDATER_PUBLIC_KEY.
    [switch]$UpdaterArtifacts
)

$ErrorActionPreference = 'Stop'

function Write-Step($msg) { Write-Host "==> $msg" -ForegroundColor Cyan }
function Write-Ok($msg)   { Write-Host "    $msg" -ForegroundColor Green }
function Write-Err($msg)  { Write-Host "    X $msg" -ForegroundColor Red }
function Write-WarnLine($msg) { Write-Host "    ! $msg" -ForegroundColor Yellow }

# -UpdaterArtifacts без ключей бессмыслен: бандлер не сможет подписать инсталлятор.
if ($UpdaterArtifacts -and $Mode -eq 'release') {
    foreach ($name in @('TAURI_SIGNING_PRIVATE_KEY', 'TAURI_UPDATER_PUBLIC_KEY')) {
        if ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable($name))) {
            Write-Err "-UpdaterArtifacts requires the $name environment variable"
            exit 1
        }
    }
}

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

# --- Tauri CLI ----------------------------------------------------------------
# Локально используется cargo-tauri; на CI-раннерах без него — npm-пакет той же
# версии, что в installer-джобе ci.yml.
if (Get-Command cargo-tauri -ErrorAction SilentlyContinue) {
    function Invoke-Tauri { & cargo tauri @args }
} else {
    Write-WarnLine "cargo-tauri not found in PATH; falling back to npx @tauri-apps/cli@2.10.0"
    function Invoke-Tauri { npx --yes '@tauri-apps/cli@2.10.0' @args }
}

if ($Mode -eq 'debug') {
    Write-Step "Building debug binary (tauri build --debug --no-bundle)..."
    Invoke-Tauri build --debug --no-bundle
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $exe = Join-Path $effectiveTarget 'debug\SoundHotkeys.exe'
    Write-Ok "Done: $exe"
} else {
    if ($UpdaterArtifacts) {
        # Временный конфиг поверх tauri.conf.json: бандлер создаёт *.sig рядом с
        # инсталлятором, pubkey нужен плагину updater на этапе 2 (роадмап 09).
        Write-Step "Building release + NSIS with updater artifacts..."
        $updaterConfig = @{
            bundle = @{ createUpdaterArtifacts = $true }
            plugins = @{ updater = @{ pubkey = $env:TAURI_UPDATER_PUBLIC_KEY.Trim() } }
        } | ConvertTo-Json -Depth 5 -Compress
        $updaterConfigPath = Join-Path ([IO.Path]::GetTempPath()) ("soundhotkeys-updater-{0}.json" -f [guid]::NewGuid())
        try {
            [IO.File]::WriteAllText($updaterConfigPath, $updaterConfig)
            Invoke-Tauri build --config $updaterConfigPath
        } finally {
            [IO.File]::Delete($updaterConfigPath)
        }
    } else {
        Write-Step "Building release + NSIS installer (tauri build)..."
        Invoke-Tauri build
    }
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $exe = Join-Path $effectiveTarget 'release\SoundHotkeys.exe'
    $nsis = Join-Path $effectiveTarget 'release\bundle\nsis'
    Write-Ok "Binary: $exe"
    Write-Ok "NSIS:   $nsis"
    if ($UpdaterArtifacts) {
        $sigs = @(Get-ChildItem -Recurse -Path $nsis -Filter '*.sig' -ErrorAction SilentlyContinue)
        if ($sigs) {
            foreach ($sig in $sigs) { Write-Ok "SIG:    $($sig.FullName)" }
        } else {
            Write-WarnLine "no *.sig files in $nsis — was TAURI_SIGNING_PRIVATE_KEY visible to the bundler?"
        }
    }
}
