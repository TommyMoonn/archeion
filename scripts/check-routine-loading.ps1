<#
.SYNOPSIS
Rejects routine visible loading copy and routine indicators outside their owner.

.DESCRIPTION
Scans the production Rust sources of the native presentation crates (ui, views
and archeion; test modules excluded) after proving the rules against the
fixtures in scripts/fixtures/routine-loading. See docs/DEVELOPMENT.md#routine-loading-check.

Copy (STATE-051, COPY-011): a string literal is visible copy unless it is an
argument of an accessible-name, log or diagnostic sink. Visible copy must not
start with routine filler (Loading, Opening, Fetching, Preparing and their
equivalents) or contain a waiting phrase. A literal led by a progressive work
verb (Saving, Scanning and similar) that ends in an ellipsis is the routine busy
shape too; only an operation's stage or measured value (COPY-016) may use it,
and never with the named filler.

Indicators (STATE-052): the routine glyph, its turning and the busy state stay
with the shared indicator, and no shared control embeds that indicator.
#>
param(
    [string[]] $Path
)

$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot -Parent
$crates = @('ui', 'views', 'archeion')

# Callees whose string arguments never reach visible copy.
$hiddenSinks = @(
    'aria_label', 'aria_description',     # accessible names
    '::loading',                          # the busy name given to ui::loading
    'eprintln',                           # the native log
    'panic', 'unreachable', 'expect'      # diagnostics
)
# Callees that carry a long-running operation's factual stage or value text.
$progressSinks = @('Running', 'Measured')
# Calls and blocks that pass a literal through to their own caller.
$transparent = @('', 'format', 'concat', 'from', 'new_static', 'Some', 'Ok', 'Err')

$filler = '(?:still\s+)?(?:loading|opening|fetching|preparing|retrieving|initiali[sz]ing|starting\s+up|getting\s+ready|waiting)(?![\w/-]|\.\w)'
$fillerStart = [regex]::new("^\s*(?:\{[^{}]*\}\s*)*$filler", 'IgnoreCase')
$waiting = [regex]::new('\b(?:please\s+wait|just\s+a\s+(?:moment|sec(?:ond)?)|one\s+moment|hang\s+tight)\b', 'IgnoreCase')
# Progressive work verbs, not -ing nouns that lead action labels (Reading, Spacing, Writing mode, Indexing options).
$busyVerbs = 'saving|scanning|syncing|checking|processing|importing|exporting|downloading|uploading|updating|installing|' +
    'applying|refreshing|copying|moving|deleting|removing|restoring|migrating|verifying|extracting|' +
    'searching|building|generating|analy[sz]ing|connecting|signing|working|computing|calculating|parsing|' +
    'creating|repairing|backing|cleaning|closing|starting|finishing|resolving|reconciling|validating|converting'
$busyShape = [regex]::new("^\s*(?:$busyVerbs)\b.*(?:…|\.\.\.)\s*$", 'Singleline, IgnoreCase')

# Each rule lets a token appear only in the named files.
$owners = @(
    @{ Rule = 'indicator-glyph'; Token = 'loader-circle'; Literal = $true; Files = @('crates/ui/src/loading.rs')
        Message = 'the routine loading glyph belongs to the shared indicator (ui::loading)' }
    @{ Rule = 'indicator-turn'; Token = 'rotate'; Files = @('crates/ui/src/loading.rs')
        Message = 'only the shared indicator turns; a routine wait uses ui::loading, and any other turning needs a fixture-backed allowance' }
    @{ Rule = 'indicator-role'; Token = 'ProgressIndicator'; Files = @('crates/ui/src/loading.rs', 'crates/ui/src/feedback.rs')
        Message = 'progress semantics belong to ui::loading and ui::operation; any other owner needs a fixture-backed allowance' }
    @{ Rule = 'indicator-busy'; Token = 'set_busy'; Files = @('crates/ui/src/loading.rs', 'crates/ui/src/feedback.rs')
        Message = 'the busy state belongs to ui::loading and a running ui::operation; any other owner needs a fixture-backed allowance' }
)

# Folder disclosure follows expansion through a quarter-turn, never a loading loop.
$disclosureTurn = [regex]::new('\Grotate\s*\(\s*gpui::radians\s*\(\s*progress\s*\*\s*std::f32::consts::FRAC_PI_2\s*,?\s*\)\s*\)')

$tokenPattern = [regex]::new(@'
(?<comment>//[^\n]*|/\*[\s\S]*?\*/)
|(?<raw>b?r(?<hashes>\#*)"[\s\S]*?"\k<hashes>)
|(?<string>b?"(?:\\[\s\S]|[^"\\])*")
|(?<char>b?'(?:\\(?:u\{[0-9A-Fa-f]{1,6}\}|x[0-9A-Fa-f]{2}|[^\n])|[^'\\\n])')
|(?<lifetime>'[A-Za-z_]\w*)
|(?<ident>[A-Za-z_]\w*!?)
|(?<open>[(\[{])
|(?<close>[)\]}])
|(?<semi>;)
|(?<path>::)
|(?<dot>\.)
|(?<other>[^\s\w])
'@, 'IgnorePatternWhitespace')

function Get-LiteralText {
    param([string] $Token)

    $start = $Token.IndexOf('"')
    $end = $Token.LastIndexOf('"')
    $Token.Substring($start + 1, $end - $start - 1) -replace '\\u\{2026\}', '…'
}

function Test-Source {
    <# Returns the violations in one file as "path:line: rule: message". #>
    param([string] $Relative, [string] $Source)

    $relative = $Relative -replace '\\', '/'
    $crate = if ($relative -match '^crates/([^/]+)/') { $Matches[1] } else { '' }
    $lineStarts = [Collections.Generic.List[int]]::new()
    $lineStarts.Add(0)
    for ($i = $Source.IndexOf("`n"); $i -ge 0; $i = $Source.IndexOf("`n", $i + 1)) {
        $lineStarts.Add($i + 1)
    }
    $lineOf = {
        param([int] $Offset)
        $index = $lineStarts.BinarySearch($Offset)
        if ($index -lt 0) { $index = (-bnot $index) - 1 }
        $index + 1
    }

    $found = [Collections.Generic.List[string]]::new()
    $report = {
        param([int] $Offset, [string] $Rule, [string] $Message)
        $found.Add("${relative}:$(& $lineOf $Offset): ${Rule}: $Message")
    }

    $tokens = @($tokenPattern.Matches($Source) | Where-Object { !$_.Groups['comment'].Success })
    $stack = [Collections.Generic.List[string]]::new()
    $previous = $null
    $beforePrevious = $null
    $testAttribute = -1
    $skipUntil = -1
    foreach ($token in $tokens) {
        $value = $token.Value
        $kind = if ($token.Groups['raw'].Success -or $token.Groups['string'].Success) { 'string' }
        elseif ($token.Groups['ident'].Success) { 'ident' }
        elseif ($token.Groups['open'].Success) { 'open' }
        elseif ($token.Groups['close'].Success) { 'close' }
        elseif ($token.Groups['semi'].Success) { 'semi' }
        else { 'other' }

        if ($kind -eq 'open') {
            $name = ''
            if ($value -eq '[' -and $previous.Value -eq '#') {
                $name = '#['
            } elseif ($previous -and $previous.Groups['ident'].Success) {
                $name = $previous.Value.TrimEnd('!')
                if ($name -ceq 'loading' -and $beforePrevious.Value -eq '::') {
                    $name = '::loading'
                }
                # A brace opens a struct literal only after a type name; blocks pass literals through.
                if ($value -eq '{' -and $name -cnotmatch '^[A-Z]') {
                    $name = ''
                }
            }
            if ($value -eq '{' -and $testAttribute -eq $stack.Count -and $skipUntil -lt 0) {
                $skipUntil = $stack.Count
            }
            $stack.Add($name)
        } elseif ($kind -eq 'close') {
            $closed = ''
            if ($stack.Count -gt 0) {
                $closed = $stack[$stack.Count - 1]
                $stack.RemoveAt($stack.Count - 1)
            }
            if ($skipUntil -eq $stack.Count -or $stack.Count -lt $testAttribute) {
                $skipUntil = -1
                $testAttribute = -1
            }
        } elseif (($kind -eq 'semi' -or $value -eq ',') -and $testAttribute -eq $stack.Count) {
            # The excluded item was a statement, field, variant, arm or parameter.
            $testAttribute = -1
        }

        # `#[cfg(test)]` and `#[test]` exclude the next item.
        if ($kind -eq 'close' -and $value -eq ')' -and $closed -ceq 'cfg' -and $previous.Value -ceq 'test' -and
            $beforePrevious.Value -eq '(' -and $stack.Count -gt 0 -and $stack[$stack.Count - 1] -eq '#[') {
            $testAttribute = $stack.Count - 1
        }
        if ($kind -eq 'ident' -and $value -ceq 'test' -and $previous.Value -eq '[' -and $beforePrevious.Value -eq '#') {
            $testAttribute = $stack.Count - 1
        }

        if ($skipUntil -lt 0) {
            if ($kind -eq 'string') {
                $text = Get-LiteralText $value
                $sink = ''
                for ($i = $stack.Count - 1; $i -ge 0; $i--) {
                    if ($stack[$i] -cnotin $transparent) {
                        $sink = $stack[$i]
                        break
                    }
                }
                if ($sink -cnotin $hiddenSinks) {
                    if ($fillerStart.IsMatch($text) -or $waiting.IsMatch($text)) {
                        & $report $token.Index 'routine-copy' "visible routine loading filler `"$text`"; show the owner's ui::loading indicator and put any description in its accessible name"
                    } elseif ($busyShape.IsMatch($text) -and $sink -cnotin $progressSinks) {
                        & $report $token.Index 'routine-copy' "visible busy text `"$text`"; only an operation's stage or measured value may describe running work"
                    }
                }
            }
            foreach ($owner in $owners) {
                $match = if ($owner.Literal) { $kind -eq 'string' -and $value.Contains($owner.Token) }
                else { $kind -eq 'ident' -and $value -ceq $owner.Token }
                if ($match -and $relative -notin $owner.Files) {
                    if ($owner.Rule -eq 'indicator-turn' -and $relative -eq 'crates/views/src/library/tree.rs' -and
                        $disclosureTurn.IsMatch($Source, $token.Index)) {
                        continue
                    }
                    & $report $token.Index $owner.Rule $owner.Message
                }
            }
            # A free call to `loading(` in ui outside its owner embeds the routine indicator.
            if ($crate -eq 'ui' -and $relative -ne 'crates/ui/src/loading.rs' -and $kind -eq 'open' -and $value -eq '(' -and
                $previous.Value -ceq 'loading' -and $beforePrevious.Value -notin @('.', 'fn')) {
                & $report $previous.Index 'indicator-embed' 'shared controls do not embed the routine indicator; the region that owns the wait calls ui::loading'
            }
        }

        $beforePrevious = $previous
        $previous = $token
    }
    $found
}

function Get-ProductionSources {
    foreach ($crate in $crates) {
        Get-ChildItem -LiteralPath (Join-Path $root "crates/$crate/src") -Recurse -File -Filter '*.rs' |
            Where-Object {
                $relative = [IO.Path]::GetRelativePath($root, $_.FullName) -replace '\\', '/'
                # Test modules live in tests.rs files or tests/ directories.
                $relative -notmatch '/tests(?:/|\.rs$)'
            }
    }
}

function Test-Fixtures {
    $fixtures = Get-ChildItem -LiteralPath (Join-Path $PSScriptRoot 'fixtures/routine-loading') -File -Filter '*.rs'
    if (@($fixtures).Count -eq 0) {
        throw 'No routine loading fixtures found'
    }
    foreach ($fixture in $fixtures) {
        $text = [IO.File]::ReadAllText($fixture.FullName)
        if ($text -notmatch '^// path: (\S+)') {
            throw "$($fixture.Name) must start with '// path: <repository path>'"
        }
        $relative = $Matches[1]
        $lines = $text -split "`n"
        $expected = for ($i = 0; $i -lt $lines.Count; $i++) {
            foreach ($rule in [regex]::Matches($lines[$i], '// reject: ([\w-]+)')) {
                "$($i + 1): $($rule.Groups[1].Value)"
            }
        }
        $actual = Test-Source $relative $text | ForEach-Object {
            if ($_ -notmatch ':(\d+): ([\w-]+):') { throw "Unexpected report: $_" }
            "$($Matches[1]): $($Matches[2])"
        }
        $difference = Compare-Object @($expected | Sort-Object) @($actual | Sort-Object)
        if ($difference) {
            $detail = $difference | ForEach-Object {
                if ($_.SideIndicator -eq '<=') { "  missed $($_.InputObject)" } else { "  unexpected $($_.InputObject)" }
            }
            throw "Routine loading check disagrees with fixture $($fixture.Name):`n$($detail -join "`n")"
        }
        Write-Host "PASS fixture $($fixture.Name): $(@($expected).Count) rejection(s)"
    }
}

# Reports quote copy; keep an ellipsis distinct from a period in console and CI logs.
$previousEncoding = [Console]::OutputEncoding
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
try {
    Test-Fixtures
    $files = if ($Path) { $Path | ForEach-Object { Get-Item -LiteralPath $_ } } else { Get-ProductionSources }
    $violations = foreach ($file in $files) {
        Test-Source ([IO.Path]::GetRelativePath($root, $file.FullName)) ([IO.File]::ReadAllText($file.FullName))
    }
    if ($violations) {
        $violations | ForEach-Object { Write-Host $_ }
        throw "Routine loading check found $(@($violations).Count) violation(s)"
    }
    Write-Host "PASS routine loading check: $(@($files).Count) production source files"
} finally {
    [Console]::OutputEncoding = $previousEncoding
}
