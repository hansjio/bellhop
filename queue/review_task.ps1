# Review gate for one task branch. Run it BEFORE reading the diff.
# It does the mechanical part of a review (scope, forbidden files, known bad patterns, the
# task's checks) so the lead only spends usage on judgment. It changes nothing.
# Usage:  powershell -ExecutionPolicy Bypass -File review_task.ps1 -Task T01 [-SkipChecks]
param(
    [Parameter(Mandatory = $true)][string]$Task,
    [switch]$SkipChecks,
    [string]$Root = ''
)

$queue = $PSScriptRoot
if (-not $Root) {
    $Root = (Resolve-Path (Join-Path $queue '..\..')).Path
}

. (Join-Path $queue 'settings.ps1')
$settings = Get-KitSettings -Root $Root
$allWorkers = @(Get-KitWorkers -Settings $settings)

$id = $Task.ToLower()
$branch = "$($settings.branchPrefix)$id"
$wt = Get-TaskWorktree -Task $id -Root $Root -Settings $settings
$taskFile = Get-ChildItem (Join-Path $queue 'tasks') -Filter "$Task*.md" | Select-Object -First 1
if (-not $taskFile) { Write-Host "No task file for $Task"; exit 2 }
$taskText = Get-Content $taskFile.FullName -Raw

function Get-Header([string]$name) {
    $m = [regex]::Match($taskText, "(?m)^- ${name}:[ \t]*(.*)$")
    if ($m.Success) { return $m.Groups[1].Value.Trim() } else { return '' }
}
$allow = @((Get-Header 'Allow') -split ';' | ForEach-Object { $_.Trim().Replace('\', '/') } | Where-Object { $_ })
$pytestFiles = Get-Header 'Pytest'
$isWeb = (Get-Header 'Web') -match '^yes'
$workerHeader = Get-Header 'Worker'

# Determine worker kind
$workerKind = 'write'
if ($workerHeader) {
    if ($workerHeader -match '^(?i)(write|search|manual)$') {
        $workerKind = $workerHeader.ToLower()
    } else {
        foreach ($w in $allWorkers) {
            if ($w.name -ieq $workerHeader) {
                $workerKind = $w.kind.ToLower()
                break
            }
        }
    }
}
$workerJsonPath = Join-Path $wt '.tmp\worker.json'
if (Test-Path $workerJsonPath) {
    try {
        $wj = Get-Content -LiteralPath $workerJsonPath -Raw | ConvertFrom-Json
        if ($wj.kind) { $workerKind = $wj.kind.ToLower() }
    } catch {}
}
if ($workerKind -ne 'manual' -and (Test-Path (Join-Path $wt '.tmp\QUESTION.md'))) {
    $workerKind = 'manual'
}

$flags = New-Object System.Collections.Generic.List[string]
function Add-Flag([string]$msg) { $script:flags.Add($msg) | Out-Null }

Set-Location $Root
git show-ref --verify --quiet "refs/heads/$branch"
if ($LASTEXITCODE -ne 0) { Write-Host "Branch $branch does not exist"; exit 2 }
$base = (git merge-base HEAD $branch).Trim()
$commits = @(git log --format='%h %s' "$base..$branch")
$files = @(git diff --name-only "$base..$branch")

Write-Host "== $Task  branch $branch  base $($base.Substring(0,7))  commits $($commits.Count)  files $($files.Count)"
$commits | ForEach-Object { Write-Host "   $_" }
git diff --stat "$base..$branch" | Select-Object -Last 1 | ForEach-Object { Write-Host "  $_" }
if ($commits.Count -eq 0 -and $workerKind -ne 'manual') { Add-Flag 'No commits on the branch (work not committed or not started).' }

# 1. Scope: every changed file must match the task's Allow list
foreach ($f in $files) {
    $ok = $false
    foreach ($a in $allow) { if ($f -like $a) { $ok = $true; break } }
    if (-not $ok) { Add-Flag "Outside the Allow list: $f" }
}

# 2. Files no task may touch unless its Allow list names them exactly
$forbidden = $settings.protectedPathPattern
foreach ($f in $files) {
    if ($f -match $forbidden -and -not ($allow -contains $f)) { Add-Flag "Protected file changed: $f" }
}

# 3. Known bad patterns in ADDED lines
$added = @(git diff -U0 "$base..$branch" | Where-Object { $_ -match '^\+' -and $_ -notmatch '^\+\+\+' })
$removed = @(git diff -U0 "$base..$branch" | Where-Object { $_ -match '^-' -and $_ -notmatch '^---' })
$patterns = $settings.badPatterns
if ($patterns) {
    foreach ($name in $patterns.Keys) {
        $pat = $patterns[$name]
        $hits = @($added | Where-Object { $_ -match $pat })
        if ($hits.Count -gt 0) {
            $sample = ($hits | Select-Object -First 2 | ForEach-Object { $_.Substring(0, [Math]::Min(110, $_.Length)) }) -join ' | '
            Add-Flag "$name x$($hits.Count): $sample"
        }
    }
}
$testPattern = '^\s*[-+]\s*(async\s+)?(def test_|it\(|test\()'
$testsAdded = @($added | Where-Object { $_ -match $testPattern }).Count
$testsRemoved = @($removed | Where-Object { $_ -match $testPattern }).Count
Write-Host "  tests added $testsAdded, removed or renamed $testsRemoved"
if ($testsRemoved -gt $testsAdded) { Add-Flag "More tests removed ($testsRemoved) than added ($testsAdded)." }
$assertRemoved = @($removed | Where-Object { $_ -match '\bassert\b|expect\(' }).Count
$assertAdded = @($added | Where-Object { $_ -match '\bassert\b|expect\(' }).Count
if ($assertRemoved -gt $assertAdded) { Add-Flag "More assertions removed ($assertRemoved) than added ($assertAdded)." }

# 4. Commit messages
$msgs = (git log --format='%B' "$base..$branch") -join "`n"
if ($msgs -match 'Co-Authored-By|Generated with') { Add-Flag 'A commit message credits an AI tool; recommit with a plain message.' }

# 5. Worktree state and report
if (Test-Path $wt) {
    $dirty = @(git -C $wt status --porcelain)
    if ($dirty.Count -gt 0) { Add-Flag "Uncommitted changes left in the worktree: $(($dirty | Select-Object -First 4) -join '; ')" }

    if ($workerKind -eq 'manual') {
        $answer = Join-Path $wt '.tmp\ANSWER.md'
        if (-not (Test-Path $answer)) {
            Add-Flag 'No .tmp\ANSWER.md (manual task may still be running).'
        } else {
            $answerLines = Get-Content $answer
            $inUnsure = $false
            foreach ($line in $answerLines) {
                $tLine = $line.Trim()
                if (-not $tLine) { continue }
                if ($tLine -match '(?i)^#+\s*unsure' -or $tLine -match '(?i)^unsure:') {
                    $inUnsure = $true
                    continue
                }
                if ($tLine -match '^#') { continue }
                if (-not $inUnsure) {
                    if ($tLine -notmatch '(?i)(https?://|www\.|source\b)') {
                        Add-Flag "Claim line without a source: $tLine"
                    }
                }
            }
        }
    } else {
        $report = Join-Path $wt '.tmp\REPORT.md'
        if (-not (Test-Path $report)) { Add-Flag 'No .tmp\REPORT.md (task may still be running).' }
        else {
            $r = Get-Content $report -Raw
            if ($r -notmatch '(?i)BEGIN\s+.*\s+REPORT' -or $r -notmatch '(?i)END\s+.*\s+REPORT') { Add-Flag 'Report markers missing.' }
            $status = [regex]::Match($r, 'STATUS:\s*(\w+)').Groups[1].Value
            Write-Host "  report status: $status"
            if ($status -and $status -ne 'DONE') { Add-Flag "Report status is $status." }
            if ($r -cmatch '(?m)^- \d+: FAIL') { Add-Flag 'The report lists a failed criterion.' }

            # Check sources for search tasks
            if ($workerKind -eq 'search') {
                $reportLines = Get-Content $report
                $currentSection = ''
                foreach ($line in $reportLines) {
                    $trimmed = $line.Trim()
                    if (-not $trimmed) { continue }
                    if ($trimmed -match '(?i)^BEGIN\s+.*\s+REPORT' -or $trimmed -match '(?i)^END\s+.*\s+REPORT') { continue }
                    if ($trimmed -match '(?i)^([A-Z_]+):\s*(.*)$') {
                        $currentSection = $Matches[1].ToUpper()
                        $inlineVal = $Matches[2].Trim()
                        if ($currentSection -eq 'UNSURE') { continue }
                        if (($currentSection -eq 'CRITERIA' -or $currentSection -eq 'CLAIMS') -and $inlineVal) {
                            if ($inlineVal -notmatch '(?i)(https?://|www\.|source\b)') {
                                Add-Flag "Claim line without a source: $inlineVal"
                            }
                        }
                        continue
                    }
                    if ($currentSection -eq 'UNSURE' -or $currentSection -eq 'CHANGED' -or $currentSection -eq 'CHECKS' -or $currentSection -eq 'DEVIATIONS') {
                        continue
                    }
                    if ($currentSection -eq 'CRITERIA' -or $currentSection -eq 'CLAIMS' -or $trimmed -match '^-') {
                        if ($trimmed -match '(?i)^-\s*(\d+:\s*(PASS|FAIL)\s*-\s*)?(.*)$') {
                            $claimText = if ($Matches[3]) { $Matches[3].Trim() } else { $trimmed }
                            if ($claimText -and $claimText -notmatch '(?i)(https?://|www\.|source\b)') {
                                Add-Flag "Claim line without a source: $trimmed"
                            }
                        } elseif ($trimmed -notmatch '(?i)(https?://|www\.|source\b)') {
                            Add-Flag "Claim line without a source: $trimmed"
                        }
                    }
                }
            }
        }
    }
} else { Add-Flag "Worktree $wt is missing; checks cannot run." }

# 6. The task's checks, run by the gate (never trust the reported result)
if (-not $SkipChecks -and (Test-Path $wt)) {
    if ($pytestFiles) {
        $pyCmd = $settings.pythonTestCommand
        Push-Location $wt
        $out = cmd /c "$pyCmd $pytestFiles 2>&1"
        $code = $LASTEXITCODE
        Pop-Location
        Write-Host "  pytest: $(($out | Select-Object -Last 1))"
        if ($code -ne 0) { Add-Flag "pytest failed (exit $code): $(($out | Select-Object -Last 6) -join ' / ')" }
    }
    $webDir = $settings.webDir
    if ($isWeb -and $webDir -and (Test-Path (Join-Path $wt $webDir))) {
        Push-Location (Join-Path $wt $webDir)
        foreach ($cmd in $settings.webCheckCommands) {
            $out = cmd /c "$cmd 2>&1"
            $code = $LASTEXITCODE
            Write-Host "  ${cmd}: exit $code  $(($out | Where-Object { $_ } | Select-Object -Last 1))"
            if ($code -ne 0) { Add-Flag "$cmd failed (exit $code): $(($out | Where-Object { $_ } | Select-Object -Last 5) -join ' / ')" }
        }
        Pop-Location
    }
}

Write-Host ''
if ($flags.Count -eq 0) { Write-Host "GATE: clean. Read the diff:  git diff $($base.Substring(0,7))..$branch" }
else {
    Write-Host "GATE: $($flags.Count) flag(s) to look at:"
    $flags | ForEach-Object { Write-Host "  - $_" }
}
exit $flags.Count
