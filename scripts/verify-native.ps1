param(
    [ValidateSet('All', 'Workspace', 'Independent', 'WindowsSmoke')]
    [string] $Scope = 'All',
    [switch] $Offline
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

function Invoke-Cargo {
    param([Parameter(ValueFromRemainingArguments)] [string[]] $Arguments)

    Write-Host "cargo $($Arguments -join ' ')"
    & cargo @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "Cargo exited with status ${LASTEXITCODE}: $($Arguments -join ' ')"
    }
}

function Test-WorkspaceGraph {
    param($Metadata)

    $allowed = @{
        archeion = @('views', 'ui', 'domain', 'renderer', 'epub')
        views = @('ui', 'domain', 'renderer', 'epub')
        domain = @('epub')
        renderer = @('epub')
        ui = @()
        epub = @()
    }
    $packages = @{}
    foreach ($package in $Metadata.packages) {
        $packages[$package.id] = $package
    }
    $members = @($Metadata.workspace_members | ForEach-Object { $packages[$_] })
    $names = @($members.name | Sort-Object)
    if (Compare-Object $names @($allowed.Keys | Sort-Object)) {
        throw "Unexpected native workspace membership: $($names -join ', ')"
    }

    foreach ($member in $members) {
        $expected = Join-Path $Metadata.workspace_root "crates/$($member.name)/Cargo.toml"
        if ([IO.Path]::GetFullPath($member.manifest_path) -cne [IO.Path]::GetFullPath($expected)) {
            throw "Unexpected manifest location for $($member.name): $($member.manifest_path)"
        }
        if ($null -eq $member.publish -or $member.publish.Count -ne 0) {
            throw "Native package $($member.name) must be private"
        }
        foreach ($dependency in $member.dependencies) {
            if ($allowed.ContainsKey($dependency.name) -and $dependency.name -notin $allowed[$member.name]) {
                throw "Disallowed native dependency: $($member.name) -> $($dependency.name)"
            }
            if ($member.name -in @('domain', 'epub') -and $dependency.name -match '^gpui(?:[-_]|$)') {
                throw "$($member.name) declares a desktop dependency: $($dependency.name)"
            }
        }
    }

    $nodes = @{}
    foreach ($node in $Metadata.resolve.nodes) {
        $nodes[$node.id] = $node
    }
    foreach ($member in $members | Where-Object { $_.name -in @('domain', 'epub') }) {
        $pending = [Collections.Generic.Stack[string]]::new()
        $visited = [Collections.Generic.HashSet[string]]::new()
        $pending.Push($member.id)
        while ($pending.Count -gt 0) {
            $id = $pending.Pop()
            if (!$visited.Add($id)) {
                continue
            }
            if ($packages[$id].name -match '^gpui(?:[-_]|$)') {
                throw "$($member.name) resolves a desktop dependency: $id"
            }
            foreach ($dependency in $nodes[$id].dependencies) {
                $pending.Push($dependency)
            }
        }
    }
}

function Test-WindowsStartup {
    param([string] $Executable)

    Write-Host "Launch $Executable (SHA-256 $((Get-FileHash -LiteralPath $Executable).Hash))"
    $app = Start-Process -FilePath $Executable -PassThru -WindowStyle Normal
    try {
        # Keep the process handle available even if the program exits during startup.
        $null = $app.Handle
        $deadline = [Diagnostics.Stopwatch]::StartNew()
        do {
            $app.Refresh()
            if ($app.HasExited) {
                throw "Archeion exited before opening a window (exit $($app.ExitCode))"
            }
            if ($app.MainWindowHandle -ne 0 -and $app.MainWindowTitle -ceq 'Archeion') {
                break
            }
            if ($deadline.Elapsed.TotalSeconds -ge 30) {
                throw 'The Archeion window did not open within 30 seconds'
            }
            Start-Sleep -Milliseconds 100
        } while ($true)

        if (!$app.CloseMainWindow() -or !$app.WaitForExit(10000)) {
            throw 'Archeion did not exit after its window was closed'
        }
        if ($app.ExitCode -ne 0) {
            throw "Archeion exited with status $($app.ExitCode) after closing its window"
        }
        Write-Host 'PASS Windows startup smoke: Archeion opened its window and exited with status 0'
        if ($env:GITHUB_OUTPUT) {
            Add-Content -LiteralPath $env:GITHUB_OUTPUT -Value 'startup_smoke=passed' -Encoding utf8
        }
    } finally {
        if (!$app.HasExited) {
            Stop-Process -InputObject $app
        }
        $app.Dispose()
    }
}

$lockMode = '--locked'
$previousCargoOffline = $env:CARGO_NET_OFFLINE
$previousRustupAutoInstall = $env:RUSTUP_AUTO_INSTALL
Push-Location (Join-Path $PSScriptRoot '..')
try {
    if (!$IsWindows) {
        throw 'Native verification requires PowerShell 7 on Windows x64 with the MSVC toolchain and Windows SDK'
    }
    if ($Offline) {
        $lockMode = '--frozen'
        $env:CARGO_NET_OFFLINE = 'true'
        $env:RUSTUP_AUTO_INSTALL = '0'
    }
    $target = 'x86_64-pc-windows-msvc'
    Write-Host "Native verification scope: $Scope ($lockMode). Windows $([Environment]::OSVersion.VersionString). PowerShell $($PSVersionTable.PSVersion)"
    & rustc --version --verbose
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to identify the workspace Rust toolchain (exit $LASTEXITCODE)"
    }

    if ($Scope -in @('All', 'Workspace')) {
        $metadata = Invoke-Cargo metadata --format-version 1 $lockMode --filter-platform $target | Out-String | ConvertFrom-Json
        Test-WorkspaceGraph $metadata
        Invoke-Cargo fmt --all --check
        Invoke-Cargo check $lockMode --workspace --all-targets --target $target
        Invoke-Cargo -Arguments @('clippy', $lockMode, '--workspace', '--all-targets', '--target', $target, '--', '-D', 'warnings')
    }
    if ($Scope -in @('All', 'Independent')) {
        Invoke-Cargo check $lockMode --package domain --all-targets --target $target
        Invoke-Cargo check $lockMode --package epub --all-targets --target $target
    }
    if ($Scope -in @('All', 'WindowsSmoke')) {
        $release = Invoke-Cargo build $lockMode --release --package archeion --target $target --message-format=json-render-diagnostics |
            ForEach-Object { ConvertFrom-Json -InputObject $_ } |
            Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -ceq 'archeion' -and $_.executable }
        if (@($release).Count -ne 1) {
            throw 'Cargo must report exactly one Archeion release executable for the Windows startup smoke'
        }
        Test-WindowsStartup $release.executable
    }
} catch {
    if ($Offline) {
        Write-Warning 'If an offline input is missing, prepare the pinned tools and Cargo sources for this checkout while connected. See docs/DEVELOPMENT.md#prepare-and-verify-offline.'
    }
    throw
} finally {
    if ($Offline) {
        $env:CARGO_NET_OFFLINE = $previousCargoOffline
        $env:RUSTUP_AUTO_INSTALL = $previousRustupAutoInstall
    }
    Pop-Location
}
