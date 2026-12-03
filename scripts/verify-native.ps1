$ErrorActionPreference = 'Stop'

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

Push-Location (Join-Path $PSScriptRoot '..')
try {
    $target = 'x86_64-pc-windows-msvc'
    $metadata = Invoke-Cargo metadata --format-version 1 --locked --filter-platform $target | Out-String | ConvertFrom-Json
    Test-WorkspaceGraph $metadata
    Invoke-Cargo fmt --all --check
    Invoke-Cargo check --locked --workspace --all-targets --target $target
    Invoke-Cargo check --locked --package domain --all-targets --target $target
    Invoke-Cargo check --locked --package epub --all-targets --target $target
} finally {
    Pop-Location
}
