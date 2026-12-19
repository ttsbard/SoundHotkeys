# cargo.ps1 — обёртка над Cargo с локальным RustBinDir и CargoTargetDir из scripts/build.local.psd1.
#
# Использование:
#   .\scripts\cargo.ps1 test --workspace
#   .\scripts\cargo.ps1 clippy --workspace '--' -D warnings
#   .\scripts\cargo.ps1 build --release -p soundhotkeys

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot

function Expand-EnvVars([string]$Value) {
    return [regex]::Replace($Value, '%([^%]+)%', {
        param($m)
        $envVal = [Environment]::GetEnvironmentVariable($m.Groups[1].Value)
        if ($null -ne $envVal -and $envVal -ne '') { return $envVal }
        return $m.Value
    })
}

$localConfig = @{}
$localConfigPath = Join-Path $PSScriptRoot 'build.local.psd1'
if (Test-Path $localConfigPath -PathType Leaf) {
    $localConfig = Import-PowerShellDataFile -LiteralPath $localConfigPath
}

$rustBinDir = if ($env:MS_RUST_BIN_DIR) { $env:MS_RUST_BIN_DIR } elseif ($localConfig.ContainsKey('RustBinDir')) { $localConfig['RustBinDir'] } else { $null }
$cargoTargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } elseif ($localConfig.ContainsKey('CargoTargetDir')) { $localConfig['CargoTargetDir'] } else { $null }

if ($rustBinDir) {
    $rustBinDir = Expand-EnvVars $rustBinDir
    if (-not [System.IO.Path]::IsPathRooted($rustBinDir)) {
        $rustBinDir = Join-Path $repoRoot $rustBinDir
    }
    $rustBinDir = [System.IO.Path]::GetFullPath($rustBinDir)
    if (-not (Test-Path $rustBinDir -PathType Container)) {
        throw "RustBinDir does not exist or is not a directory: $rustBinDir"
    }
    $rustBinNormalized = $rustBinDir.TrimEnd('\')
    $otherEntries = @(($env:PATH -split ';') | Where-Object {
        $_ -and $_.TrimEnd('\') -ne $rustBinNormalized
    })
    $env:PATH = (@($rustBinDir) + $otherEntries) -join ';'
}

if ($cargoTargetDir) {
    $cargoTargetDir = Expand-EnvVars $cargoTargetDir
    if (-not [System.IO.Path]::IsPathRooted($cargoTargetDir)) {
        $cargoTargetDir = Join-Path $repoRoot $cargoTargetDir
    }
    $cargoTargetDir = [System.IO.Path]::GetFullPath($cargoTargetDir)
    $env:CARGO_TARGET_DIR = $cargoTargetDir
}

$ErrorActionPreference = 'Continue'
& cargo @args
exit $LASTEXITCODE
