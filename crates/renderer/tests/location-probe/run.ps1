param([switch] $BuildOnly)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot/../../../..").Path
$reference = Join-Path $repo '.project/archeion-reader-spike'
foreach ($line in Get-Content "$repo/.plans/archeion-gpui-migration/reader-baseline.sha256") {
    $hash, $path = $line -split '  ', 2
    if ((Get-FileHash -LiteralPath (Join-Path $reference $path)).Hash -ine $hash) {
        throw "Reader reference differs at $path"
    }
}

$probe = Join-Path $repo ".agent-work/gpui-epub-foundation/location-$([guid]::NewGuid().ToString('N'))"
$render = Join-Path $probe 'crates/renderer'
New-Item -ItemType Directory "$render/examples" -Force | Out-Null
Copy-Item -LiteralPath "$reference/crates/renderer/src" -Destination "$render/src" -Recurse
Copy-Item -LiteralPath "$repo/crates/epub" -Destination "$probe/crates/epub" -Recurse
Copy-Item -LiteralPath "$repo/Cargo.lock", "$repo/rust-toolchain.toml" -Destination $probe

$workspace = Get-Content "$repo/Cargo.toml" -Raw
$workspace = $workspace -replace '(?s)members = \[.*?\]\r?\ndefault-members = \[.*?\]\r?\n', "members = [`"crates/epub`", `"crates/renderer`"]`n"
$workspace = $workspace.Replace('views = { path = "crates/views" }', 'epub = { path = "crates/epub" }')
$workspace = $workspace.Replace('[workspace.dependencies]', "[workspace.dependencies]`nunicode-segmentation = `"=1.13.3`"")
Set-Content "$probe/Cargo.toml" $workspace -Encoding utf8

$manifest = Get-Content "$reference/crates/renderer/Cargo.toml" -Raw
$manifest += @'

[dev-dependencies]
gpui_platform.workspace = true
zip.workspace = true
sha2 = "=0.10.9"
tempfile = "=3.27.0"
'@
Set-Content "$render/Cargo.toml" $manifest -Encoding utf8

# Swap only publication intake in this disposable copy. Paint, layout, hit
# testing, XHTML projection, and selection are the preserved renderer sources.
$book = Get-Content "$render/src/book.rs" -Raw
$start = $book.IndexOf('impl Book {')
$end = $book.IndexOf("fn tag<'a>", $start)
$book = $book.Substring(0, $start) + "include!(`"publication.rs`");`n`n" + $book.Substring($end)
$book = $book.Replace('ImageResource, ', '').Replace(', path::Path', '')
Set-Content "$render/src/book.rs" $book -Encoding utf8
Copy-Item -LiteralPath "$PSScriptRoot/publication.rs" -Destination "$render/src/publication.rs"
Copy-Item -LiteralPath "$PSScriptRoot/probe.rs" -Destination "$render/examples/location.rs"

$priorTarget = $env:CARGO_TARGET_DIR
$env:CARGO_TARGET_DIR = Join-Path $repo 'target'
Push-Location $probe
try {
    cargo metadata --offline --format-version 1 --filter-platform x86_64-pc-windows-msvc > $null
    if ($LASTEXITCODE -ne 0) { throw 'Probe lock resolution failed' }
    cargo build --frozen -p renderer --features test-support --example location
    if ($LASTEXITCODE -ne 0) { throw 'Probe build failed' }
    $exe = Join-Path $probe 'location.exe'
    Copy-Item -LiteralPath (Join-Path $env:CARGO_TARGET_DIR 'debug/examples/location.exe') -Destination $exe
    Write-Host "Probe workspace $probe"
    Get-FileHash -LiteralPath "$probe/Cargo.lock", $exe | Format-List Hash, Path
    if (!$BuildOnly) {
        & $exe
        if ($LASTEXITCODE -ne 0) { throw "Location probe exited with status $LASTEXITCODE" }
    }
} finally {
    Pop-Location
    $env:CARGO_TARGET_DIR = $priorTarget
}
