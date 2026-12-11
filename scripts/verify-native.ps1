param(
    # Routine scopes open no windows. Smoke, Native and Ime require an isolated desktop.
    [ValidateSet('Routine', 'Workspace', 'Independent', 'Smoke', 'Native', 'Ime')]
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

function Invoke-NativeHostTests {
    param([string[]] $Selection, [int] $Threads = 1)

    $arguments = @(
        'test', $lockMode, '--release', '--package', 'archeion', '--bin', 'archeion',
        '--features', 'native-tests', '--target', $target, '--',
        '--format', 'pretty', '--test-threads', "$Threads"
    ) + $Selection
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
    $imeTest = 'host::tests::text::ime_composition_commits_and_cancels_in_the_text_field'

    if ($Scope -in @('Routine', 'Workspace')) {
        $metadata = Invoke-Cargo metadata --format-version 1 $lockMode --filter-platform $target | Out-String | ConvertFrom-Json
        Test-WorkspaceGraph $metadata
        Invoke-Cargo fmt --all --check
        Invoke-Cargo check $lockMode --workspace --all-targets --target $target
        Invoke-Cargo -Arguments @('clippy', $lockMode, '--workspace', '--all-targets', '--target', $target, '--', '-D', 'warnings')
        # The interactive host suite compiles only on request; lint it without running it.
        Invoke-Cargo -Arguments @('clippy', $lockMode, '--package', 'archeion', '--all-targets', '--features', 'native-tests', '--target', $target, '--', '-D', 'warnings')
        & (Join-Path $PSScriptRoot 'check-routine-loading.ps1')
        # Every package's non-interactive tests. Independent tests domain and epub against their own graphs.
        Invoke-Cargo test $lockMode --workspace --exclude domain --exclude epub --target $target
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
    if ($Scope -eq 'Smoke') {
        $results = Invoke-NativeHostTests (@('--exact') + $smokeTests)
        Assert-Passed $results $smokeTests
        Write-Host 'PASS Windows smoke: isolated Archeion processes opened real windows and exited cleanly'
        if ($env:GITHUB_OUTPUT) {
            Add-Content -LiteralPath $env:GITHUB_OUTPUT -Value 'startup_smoke=passed' -Encoding utf8
        }
    }
    if ($Scope -eq 'Native') {
        # These probes observe private process, window and filesystem state.
        # They do not depend on activation, which can change even between
        # two tests that post their own input (for example, to close a menu).
        $independentTests = @(
            'host::tests::controls::controls_keep_role_heights_alignment_and_figures_under_text_scale_and_density'
            'host::tests::fonts::bundled_and_installed_font_roles_resolve_with_weights_coverage_and_fallback'
            'host::tests::watching::external_changes_update_the_presented_library'
            'host::tests::watching::live_refresh_reports_replacements_and_junctions_without_adding_linked_books'
            'host::tests::watching::overflow_reconciles_books_whose_notifications_were_lost'
            'host::tests::watching::a_failed_refresh_keeps_the_books_and_offers_a_rescan'
            'host::tests::watching::a_stopped_watch_is_reported_and_a_rescan_resumes_live_refresh'
        )
        # Bound concurrent application and capture work on the Windows runner.
        $independent = Invoke-NativeHostTests (@('--exact') + $independentTests) -Threads 2
        Assert-Passed $independent $independentTests

        $skips = @($smokeTests + $independentTests + @($imeTest) | ForEach-Object { '--skip', $_ })
        $results = Invoke-NativeHostTests (@('host::tests::') + $skips)
        Assert-Passed $results @(
            # Real-window intermediate states (STATE-053).
            'host::tests::loading::one_routine_indicator_keeps_its_owner_and_anchor_through_each_episode'
            'host::tests::readiness::book_details_publish_only_the_current_books_resolved_reading_data'
            'host::tests::outcomes::outcomes_are_truthful_owned_once_and_keep_their_region'
            # Real input, UI Automation focus and deactivation.
            'host::tests::menus::menus_and_pickers_move_real_keyboard_focus_and_open_with_shift_f10'
            'host::tests::overlays::overlays_move_real_keyboard_focus_and_popups_close_on_focus_loss_and_deactivation'
            'host::tests::tooltips::a_tooltip_closes_when_its_window_is_deactivated'
        )
        $summary = @($results | Select-String -CaseSensitive '^test result: ok\. (\d+) passed; 0 failed')
        if ($summary.Count -ne 1 -or [int] $summary[0].Matches[0].Groups[1].Value -lt 1) {
            throw 'The native integration suite did not report a passing execution'
        }
        $ignored = @($results | Where-Object {
            $_ -cmatch '^test .+ \.\.\. ignored\b' -and $_ -cnotmatch 'ignored, child process entry point$'
        })
        if ($ignored.Count) {
            throw "Unexpected ignored native tests: $($ignored -join ', ')"
        }
        $passed = $independentTests.Count + [int] $summary[0].Matches[0].Groups[1].Value
        Write-Host "PASS native integration: $passed real-window tests. Japanese IME has a separate test-ime scope."
        if ($env:GITHUB_OUTPUT) {
            Add-Content -LiteralPath $env:GITHUB_OUTPUT -Value 'native_integration=passed' -Encoding utf8
        }
    }
    if ($Scope -eq 'Ime') {
        $results = Invoke-NativeHostTests @('--ignored', '--exact', $imeTest)
        Assert-Passed $results @($imeTest)
        Write-Host 'PASS native Japanese IME composition and cancellation'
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
