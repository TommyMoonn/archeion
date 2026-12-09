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
        & (Join-Path $PSScriptRoot 'check-routine-loading.ps1')
        # The shared controls' behavior, including held, pending and terminal states on a controlled clock.
        Invoke-Cargo test $lockMode --package ui --target $target
    }
    if ($Scope -in @('All', 'Independent')) {
        Invoke-Cargo check $lockMode --package domain --all-targets --target $target
        Invoke-Cargo check $lockMode --package epub --all-targets --target $target
        # Each GPUI-free package's own tests, against its own dependency graph.
        Invoke-Cargo test $lockMode --package domain --target $target
        Invoke-Cargo test $lockMode --package epub --target $target
    }
    if ($Scope -in @('All', 'WindowsSmoke')) {
        $release = Invoke-Cargo build $lockMode --release --package archeion --target $target --message-format=json-render-diagnostics |
            ForEach-Object { ConvertFrom-Json -InputObject $_ } |
            Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -ceq 'archeion' -and $_.executable }
        if (@($release).Count -ne 1) {
            throw 'Cargo must report exactly one Archeion release executable for the Windows startup smoke'
        }
        Write-Host "Built $($release.executable) (SHA-256 $((Get-FileHash -LiteralPath $release.executable).Hash))"

        $startupTest = 'host::tests::native_processes_elect_an_owner_close_independently_and_recover'
        $activationTest = 'host::tests::external_epubs_launch_and_reuse_real_windows_without_opening_the_library'
        # Real-window intermediate states: one routine indicator, scoped publication and terminal outcomes (STATE-053).
        $intermediateTests = @(
            'host::tests::loading::one_routine_indicator_keeps_its_owner_and_anchor_through_each_episode'
            'host::tests::readiness::book_details_publish_only_the_current_books_resolved_reading_data'
            'host::tests::outcomes::outcomes_are_truthful_owned_once_and_keep_their_region'
        )
        # Streamed, so a failing test's report reaches the log before Cargo's status throws.
        Invoke-Cargo -Arguments @('test', $lockMode, '--release', '--package', 'archeion', '--bin', 'archeion', '--target', $target, '--', '--format', 'pretty', '--test-threads', '1') |
            Tee-Object -Variable startupResults | Write-Host
        if ($startupResults -cnotcontains "test $startupTest ... ok") {
            throw 'Windows startup smoke did not report a passing execution'
        }
        if ($startupResults -cnotcontains "test $activationTest ... ok") {
            throw 'Windows external EPUB activation did not report a passing execution'
        }
        foreach ($test in $intermediateTests) {
            if ($startupResults -cnotcontains "test $test ... ok") {
                throw "Intermediate-state probe $test did not report a passing execution"
            }
        }
        Write-Host 'PASS Windows startup smoke: isolated Archeion processes opened real windows and exited cleanly'
        if ($env:GITHUB_OUTPUT) {
            Add-Content -LiteralPath $env:GITHUB_OUTPUT -Value 'startup_smoke=passed' -Encoding utf8
        }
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
