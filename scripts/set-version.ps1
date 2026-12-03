#requires -Version 7.0

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

. (Join-Path $PSScriptRoot "Cli.Common.ps1")

$cli = ConvertFrom-CliArguments -Arguments $args -OptionSpecs @{
    version = @{ Aliases = @('-Version') }
    project = @{ Aliases = @('-p', '-ProjectRoot'); Default = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path }
} -Positionals @('version')

if ($cli['help']) {
    Write-CliHelp @'
Usage: .\scripts\set-version.ps1 VERSION [options]

Arguments:
  VERSION                       Semantic version to apply.

Options:
  -p, --project <path>          Project root to update.
  -h, --help                    Show this help.

Legacy -Version and -ProjectRoot flags remain accepted for compatibility.
'@
    return
}

$Version = [string]$cli['version']
$ProjectRoot = $cli['project']

$semVerPattern = '^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$'
if ([string]::IsNullOrWhiteSpace($Version) -or $Version -notmatch $semVerPattern) {
    throw "VERSION must be a valid semantic version."
}

$ProjectRoot = [System.IO.Path]::GetFullPath($ProjectRoot).TrimEnd([char[]]@('\', '/'))

function Set-FirstRegexValue {
    param(
        [Parameter(Mandatory)]
        [string]$Source,

        [Parameter(Mandatory)]
        [regex]$Pattern,

        [Parameter(Mandatory)]
        [string]$Value,

        [Parameter(Mandatory)]
        [string]$Description
    )

    $match = $Pattern.Match($Source)
    if (-not $match.Success) {
        throw "Unable to locate $Description."
    }

    return $Pattern.Replace(
        $Source,
        { param($current) "$($current.Groups[1].Value)$Value$($current.Groups[2].Value)" },
        1
    )
}

if ($null -eq (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "Required command is not available: cargo"
}

$paths = [ordered]@{
    Package = Join-Path $ProjectRoot "package.json"
    CargoToml = Join-Path $ProjectRoot "src-tauri/Cargo.toml"
    CargoLock = Join-Path $ProjectRoot "src-tauri/Cargo.lock"
    TauriConfig = Join-Path $ProjectRoot "src-tauri/tauri.conf.json"
}

foreach ($path in $paths.Values) {
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        throw "Required version file does not exist: $path"
    }
}

$backups = @{}
foreach ($entry in $paths.GetEnumerator()) {
    $backups[$entry.Key] = [System.IO.File]::ReadAllBytes($entry.Value)
}

$utf8WithoutBom = [System.Text.UTF8Encoding]::new($false)
$cargoVersionPattern = [regex]::new('(?ms)(^\[package\]\s*.*?^version\s*=\s*")[^"]+("\s*$)')
$cargoLockVersionPattern = [regex]::new(
    '(?ms)(^\[\[package\]\]\s*\r?\nname\s*=\s*"archeion"\s*\r?\nversion\s*=\s*")[^"]+("\s*$)'
)
$tauriVersionPattern = [regex]::new('(?m)(^\s*"version"\s*:\s*")[^"]+("\s*,?\s*$)')

Write-CliHeading "Updating Archeion to $Version"

Push-Location $ProjectRoot
try {
    Write-CliStep -Current 1 -Total 4 -Message "Updating package metadata"
    $packageJson = Get-Content -Raw -LiteralPath $paths.Package
    $updatedPackageJson = Set-FirstRegexValue `
        -Source $packageJson `
        -Pattern $tauriVersionPattern `
        -Value $Version `
        -Description "package.json version"
    [System.IO.File]::WriteAllText($paths.Package, $updatedPackageJson, $utf8WithoutBom)

    Write-CliStep -Current 2 -Total 4 -Message "Updating Cargo metadata"
    $cargoToml = Get-Content -Raw -LiteralPath $paths.CargoToml
    $updatedCargoToml = Set-FirstRegexValue `
        -Source $cargoToml `
        -Pattern $cargoVersionPattern `
        -Value $Version `
        -Description "src-tauri/Cargo.toml package.version"
    [System.IO.File]::WriteAllText($paths.CargoToml, $updatedCargoToml, $utf8WithoutBom)

    $cargoLock = Get-Content -Raw -LiteralPath $paths.CargoLock
    $updatedCargoLock = Set-FirstRegexValue `
        -Source $cargoLock `
        -Pattern $cargoLockVersionPattern `
        -Value $Version `
        -Description "src-tauri/Cargo.lock Archeion package.version"
    [System.IO.File]::WriteAllText($paths.CargoLock, $updatedCargoLock, $utf8WithoutBom)

    Write-CliStep -Current 3 -Total 4 -Message "Updating Tauri configuration"
    $tauriConfig = Get-Content -Raw -LiteralPath $paths.TauriConfig
    $updatedTauriConfig = Set-FirstRegexValue `
        -Source $tauriConfig `
        -Pattern $tauriVersionPattern `
        -Value $Version `
        -Description "src-tauri/tauri.conf.json version"
    [System.IO.File]::WriteAllText($paths.TauriConfig, $updatedTauriConfig, $utf8WithoutBom)

    Write-CliStep -Current 4 -Total 4 -Message "Validating release metadata"
    Push-Location (Split-Path -Parent $paths.CargoToml)
    try {
        & cargo metadata --locked --format-version 1 --no-deps | Out-Null
        if ($LASTEXITCODE -ne 0) {
            throw "Cargo rejected the updated manifest and lockfile."
        }
    }
    finally {
        Pop-Location
    }

    & (Join-Path $PSScriptRoot "check-release.ps1") '--project' $ProjectRoot

    Write-CliSuccess "Version update complete"
    Write-CliDetail -Label "Version" -Value $Version
    Write-CliDetail -Label "Next" -Value "Add the dated changelog section before creating the release tag."
}
catch {
    $updateFailure = $_

    try {
        foreach ($entry in $paths.GetEnumerator()) {
            [System.IO.File]::WriteAllBytes($entry.Value, $backups[$entry.Key])
        }
    }
    catch {
        $restoreFailure = $_
        throw "Version update failed: $($updateFailure.Exception.Message) Restoring the original version files also failed: $($restoreFailure.Exception.Message)"
    }

    Write-CliWarning "Version update failed. Original version files were restored."
    throw $updateFailure
}
finally {
    Pop-Location
}
