# Full test suite and build checks on one exact commit, in a clean worktree.
# Changes nothing in the main checkout except logs under .tmp.
# Usage: powershell -ExecutionPolicy Bypass -File check_round.ps1 -Commit <sha> [-Remove] [-Root <path>]
param(
    [Parameter(Mandatory = $true)][string]$Commit,
    [switch]$Remove,
    [string]$Root = ''
)

$ErrorActionPreference = 'Stop'
$queue = $PSScriptRoot
if (-not $Root) {
    $Root = (Resolve-Path (Join-Path $queue '..\..')).Path
}

. (Join-Path $queue 'settings.ps1')
$settings = Get-KitSettings -Root $Root

$sha = (& git -C $Root rev-parse --short $Commit 2>$null)
if (-not $sha) {
    $sha = $Commit
} else {
    $sha = $sha.Trim()
}

$logDir = Join-Path (Join-Path $Root '.tmp') "check_$sha"
New-Item -ItemType Directory -Force -Path $logDir | Out-Null

$wtRoot = $settings.worktreeRoot
$wt = if ([System.IO.Path]::IsPathRooted($wtRoot)) {
    Join-Path $wtRoot "check-$sha"
} else {
    Join-Path (Join-Path $Root $wtRoot) "check-$sha"
}

$prevEAP = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
if (Test-Path $wt) {
    git -C $Root worktree remove --force $wt 2>$null | Out-Null
    git -C $Root worktree prune 2>$null | Out-Null
}

git -C $Root worktree add --detach $wt $Commit 2>$null | Out-Null
$code = $LASTEXITCODE
$ErrorActionPreference = $prevEAP
if ($code -ne 0) {
    Write-Host "Failed to create worktree at $Commit"
    exit 1
}

New-Item -ItemType Directory -Force -Path (Join-Path $wt '.tmp') | Out-Null

$failed = $false

# 1. Full test command
$testCmd = $settings.fullTestCommand
if ($testCmd) {
    Push-Location $wt
    $logFile = Join-Path $logDir 'suite.log'
    cmd /c "$testCmd > `"$logFile`" 2>&1"
    $code = $LASTEXITCODE
    Pop-Location
    $lastLine = ''
    if (Test-Path $logFile) {
        $lastLine = (Get-Content $logFile | Where-Object { $_.Trim() } | Select-Object -Last 1)
    }
    Write-Host "$testCmd exit $code : $lastLine"
    if ($code -ne 0) {
        $failed = $true
    }
}

# 2. Web checks and optional web build
$webDir = $settings.webDir
if ($webDir -and (Test-Path (Join-Path $wt $webDir))) {
    $webPath = Join-Path $wt $webDir
    Push-Location $webPath

    $webInstall = $settings.webInstallCommand
    if ($webInstall -and -not (Test-Path (Join-Path $webPath 'node_modules'))) {
        $installLog = Join-Path $logDir 'web_install.log'
        cmd /c "$webInstall > `"$installLog`" 2>&1"
        $code = $LASTEXITCODE
        Write-Host "$webInstall exit $code"
        if ($code -ne 0) { $failed = $true }
    }

    $checkIdx = 0
    foreach ($cmd in $settings.webCheckCommands) {
        $checkIdx++
        $checkLog = Join-Path $logDir "web_check_$checkIdx.log"
        cmd /c "$cmd > `"$checkLog`" 2>&1"
        $code = $LASTEXITCODE
        $lastLine = ''
        if (Test-Path $checkLog) {
            $lastLine = (Get-Content $checkLog | Where-Object { $_.Trim() } | Select-Object -Last 1)
        }
        Write-Host "$cmd exit $code : $lastLine"
        if ($code -ne 0) { $failed = $true }
    }

    $buildCmd = $settings.webBuildCommand
    if ($buildCmd) {
        $buildLog = Join-Path $logDir 'web_build.log'
        cmd /c "$buildCmd > `"$buildLog`" 2>&1"
        $code = $LASTEXITCODE
        $lastLine = ''
        if (Test-Path $buildLog) {
            $lastLine = (Get-Content $buildLog | Where-Object { $_.Trim() } | Select-Object -Last 1)
        }
        Write-Host "$buildCmd exit $code : $lastLine"
        if ($code -ne 0) { $failed = $true }
    }

    Pop-Location
}

# 3. Check for leftover files outside .tmp/
$leftovers = @(& git -C $wt status --porcelain | Where-Object { $_ -notmatch '[\s\?]\.tmp[/\\]' -and $_ -notmatch '^\?\?\s*\.tmp[/\\]' })
if ($leftovers.Count -gt 0) {
    Write-Host "Leftover files outside .tmp: $($leftovers -join '; ')"
    $failed = $true
}

# 4. Remove worktree if requested
if ($Remove) {
    $prevEAP = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    git -C $Root worktree remove --force $wt 2>$null | Out-Null
    git -C $Root worktree prune 2>$null | Out-Null
    $ErrorActionPreference = $prevEAP
}

# 5. Result
if ($failed) {
    Write-Host "ROUND: FAILED"
    exit 1
} else {
    Write-Host "ROUND: clean"
    exit 0
}
