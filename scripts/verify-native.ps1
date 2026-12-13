param(
    # Routine scopes open no windows. Smoke and Native require an isolated desktop.
    [ValidateSet('Routine', 'Workspace', 'Static', 'Tests', 'Release', 'Independent', 'NativeBuild', 'Smoke', 'Native')]
    [string] $Scope = 'Routine',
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

function Get-NativeTestArguments {
    @(
        'test', $lockMode, '--release', '--package', 'archeion', '--bin', 'archeion',
        # Keep host backtraces without recompiling all release dependencies with debug info.
        '--config', 'profile.release.package.archeion.debug="line-tables-only"',
        '--features', 'native-tests', '--target', $target
    )
}

function Invoke-NativeHostTests {
    param([string[]] $Selection, [switch] $List)

    $mode = if ($List) { @('--list', '--format', 'terse') } else { @('--format', 'pretty', '--test-threads', '1') }
    $arguments = (Get-NativeTestArguments) + '--' + $mode + $Selection
    # Streamed, so a failing test's report reaches the log before Cargo's status throws.
    Invoke-Cargo -Arguments $arguments | Tee-Object -Variable results | Write-Host
    $results
}

function Assert-Passed {
    param([string[]] $Results, [string[]] $Tests)

    foreach ($test in $Tests) {
        if ($Results -cnotcontains "test $test ... ok") {
            throw "$test did not report a passing execution"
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

    # Process lifecycle: single-instance election, external EPUB activation and shutdown.
    $smokeTests = @(
        'host::tests::native_processes_elect_an_owner_close_independently_and_recover'
        'host::tests::external_epubs_report_their_problem_or_an_unavailable_reader_without_a_window'
    )

    if ($Scope -in @('Routine', 'Workspace', 'Static')) {
        Invoke-Cargo fmt --all --check
        & (Join-Path $PSScriptRoot 'check-routine-loading.ps1')
        $metadata = Invoke-Cargo metadata --format-version 1 $lockMode --filter-platform $target | Out-String | ConvertFrom-Json
        Test-WorkspaceGraph $metadata
        Invoke-Cargo check $lockMode --workspace --all-targets --target $target
        Invoke-Cargo -Arguments @('clippy', $lockMode, '--workspace', '--all-targets', '--target', $target, '--', '-D', 'warnings')
        # The interactive host suite compiles only on request; lint it without running it.
        Invoke-Cargo -Arguments @('clippy', $lockMode, '--package', 'archeion', '--all-targets', '--features', 'native-tests', '--target', $target, '--', '-D', 'warnings')
    }
    if ($Scope -in @('Routine', 'Workspace', 'Tests')) {
        # Every package's non-interactive tests. Independent tests domain and epub against their own graphs.
        Invoke-Cargo test $lockMode --workspace --exclude domain --exclude epub --target $target
    }
    if ($Scope -in @('Routine', 'Workspace', 'Release')) {
        $release = Invoke-Cargo build $lockMode --release --package archeion --target $target --message-format=json-render-diagnostics |
            ForEach-Object { ConvertFrom-Json -InputObject $_ } |
            Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -ceq 'archeion' -and $_.executable }
        if (@($release).Count -ne 1) {
            throw 'Cargo must report exactly one Archeion release executable'
        }
        Write-Host "Built $($release.executable) (SHA-256 $((Get-FileHash -LiteralPath $release.executable).Hash))"
    }
    if ($Scope -in @('Routine', 'Independent')) {
        Invoke-Cargo check $lockMode --package domain --all-targets --target $target
        Invoke-Cargo check $lockMode --package epub --all-targets --target $target
        # Each GPUI-free package's own tests, against its own dependency graph.
        Invoke-Cargo test $lockMode --package domain --target $target
        Invoke-Cargo test $lockMode --package epub --target $target
    }
    if ($Scope -eq 'NativeBuild') {
        Invoke-Cargo -Arguments ((Get-NativeTestArguments) + '--no-run')
    }
    if ($Scope -eq 'Smoke') {
        $results = Invoke-NativeHostTests (@('--exact') + $smokeTests)
        Assert-Passed $results $smokeTests
        Write-Host 'PASS Windows smoke: isolated Archeion processes opened real windows and exited cleanly'
        if ($env:GITHUB_OUTPUT) {
            Add-Content -LiteralPath $env:GITHUB_OUTPUT -Value 'startup_smoke=passed' -Encoding utf8
        }
    }
    if ($Scope -eq 'Native') {
        # Every real-window test of the production host except the smoke cases
        # and the child-process entry point. Each runs its own process over a
        # disposable root and drives it through UI Automation and window
        # messages, not foreground input.
        $selection = @('host::tests::') + @(
            @($smokeTests) + 'host::tests::child' | ForEach-Object { '--skip', $_ }
        )
        $nativeTests = @(
            Invoke-NativeHostTests -List $selection |
                Select-String -CaseSensitive '^(host::tests::\S+): test$' |
                ForEach-Object { $_.Matches[0].Groups[1].Value }
        )
        if ($nativeTests.Count -eq 0) {
            throw 'The native integration suite selected no tests'
        }
        # One at a time: a window another test opens can take activation away.
        $results = Invoke-NativeHostTests $selection
        # Each selected test must report its own pass. An ignored or
        # unexecuted test fails the scope instead of shrinking it.
        Assert-Passed $results $nativeTests
        $summary = @($results | Select-String -CaseSensitive '^test result: ok\. (\d+) passed; 0 failed; 0 ignored;')
        if ($summary.Count -ne 1 -or [int] $summary[0].Matches[0].Groups[1].Value -ne $nativeTests.Count) {
            throw "The native integration suite must pass all $($nativeTests.Count) selected tests with none ignored"
        }
        Write-Host "PASS native integration: $($nativeTests.Count) real-window tests"
        if ($env:GITHUB_OUTPUT) {
            Add-Content -LiteralPath $env:GITHUB_OUTPUT -Value 'native_integration=passed' -Encoding utf8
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
