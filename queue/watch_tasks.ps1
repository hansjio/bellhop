# Waits for worker tasks. Costs no model usage: the lead starts it in the background and is woken when it exits.
#   exit 0 = every task in -Tasks and -Next wrote .tmp\REPORT.md
#   exit 3 = at least one task looks stuck, or start_task failed
#   exit 4 = time limit reached
param(
    [string[]]$Tasks = @(),
    [string[]]$Next = @(),
    [string]$Root = '',
    [switch]$KeepWindows,
    [int]$TimeoutMinutes = 0,
    [int]$StallMinutes = 0,
    [int]$PollSeconds = 0,
    [int]$MaxRunning = 0
)

$ErrorActionPreference = 'Stop'
$queue = $PSScriptRoot
if (-not $Root) {
    $Root = (Resolve-Path (Join-Path $queue '..\..')).Path
}

. (Join-Path $queue 'settings.ps1')
$settings = Get-KitSettings -Root $Root

if ($TimeoutMinutes -le 0) { $TimeoutMinutes = $settings.timeoutMinutes }
if ($StallMinutes -le 0)   { $StallMinutes = $settings.stallMinutes }
if ($PollSeconds -le 0)    { $PollSeconds = $settings.pollSeconds }
if ($MaxRunning -le 0)     { $MaxRunning = $settings.maxRunning }

$taskIds = @($Tasks | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
$nextQueue = New-Object System.Collections.Generic.Queue[string]
if ($Next) {
    foreach ($item in ($Next | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })) {
        $nextQueue.Enqueue($item)
    }
}

if ($taskIds.Count -eq 0 -and $nextQueue.Count -eq 0) {
    throw "Must specify -Tasks or -Next"
}

$watched = New-Object System.Collections.Generic.List[string]
$allExpected = New-Object System.Collections.Generic.List[string]
foreach ($t in $taskIds) {
    $watched.Add($t)
    $allExpected.Add($t)
}
foreach ($n in $nextQueue) {
    $allExpected.Add($n)
}

$started = Get-Date
$seen = @{}
$reportFp = @{}
$closedWindows = @{}

function Get-Fingerprint([string]$wt) {
    $head = (& git -C $wt rev-parse HEAD 2>$null) -join ''
    $status = (& git -C $wt status --porcelain 2>$null) -join '|'
    $stat = (& git -C $wt diff --shortstat 2>$null) -join ''
    return "$head|$status|$stat"
}

while ($true) {
    $now = Get-Date
    $done = @()
    $stuck = @()
    $running = @()

    foreach ($t in $watched) {
        $wt = Get-TaskWorktree -Task $t -Root $Root -Settings $settings
        if (-not (Test-Path $wt)) {
            $stuck += "$t (no worktree: not started?)"
            continue
        }
        $reportFile = Join-Path $wt '.tmp\REPORT.md'
        if (Test-Path $reportFile) {
            $done += $t
            $fp = Get-Fingerprint $wt
            if ($reportFp.ContainsKey($t)) {
                if ($reportFp[$t] -eq $fp) {
                    if (-not $KeepWindows -and -not $closedWindows.ContainsKey($t)) {
                        $closeScript = Join-Path $queue 'close_window.ps1'
                        & $closeScript -Task $t -Root $Root
                        $closedWindows[$t] = $true
                        Write-Host "CLOSED WINDOW: $t"
                    }
                } else {
                    $reportFp[$t] = $fp
                }
            } else {
                $reportFp[$t] = $fp
            }
            continue
        }

        # Running task (no report yet)
        $fp = Get-Fingerprint $wt
        if (-not $seen.ContainsKey($t) -or $seen[$t].Fp -ne $fp) {
            $seen[$t] = @{ Fp = $fp; At = $now }
        }
        $idle = [int]($now - $seen[$t].At).TotalMinutes
        if ($idle -ge $StallMinutes) {
            $stuck += "$t (no change for $idle min)"
        } else {
            $running += $t
        }
    }

    if ($stuck.Count -gt 0) {
        Write-Host "STUCK: $($stuck -join '; ')"
        Write-Host "DONE: $($done -join ', ')   RUNNING: $($running -join ', ')"
        exit 3
    }

    # Start queued tasks from -Next if running < MaxRunning
    while ($running.Count -lt $MaxRunning -and $nextQueue.Count -gt 0) {
        $nextId = $nextQueue.Dequeue()
        $startScript = Join-Path $queue 'start_task.ps1'
        $startParams = @{ Task = $nextId }
        $cmd = Get-Command $startScript -ErrorAction SilentlyContinue
        if ($cmd -and $cmd.Parameters.ContainsKey('Root') -and $Root) {
            $startParams['Root'] = $Root
        }
        try {
            & $startScript @startParams
            if ($LASTEXITCODE -ne 0) {
                Write-Host "START FAILED: $nextId"
                exit 3
            }
        } catch {
            Write-Host "START FAILED: $nextId"
            exit 3
        }
        Write-Host "STARTED: $nextId"
        $watched.Add($nextId)

        $nextWt = Get-TaskWorktree -Task $nextId -Root $Root -Settings $settings
        $nextReport = Join-Path $nextWt '.tmp\REPORT.md'
        if (Test-Path $nextReport) {
            $done += $nextId
            $reportFp[$nextId] = Get-Fingerprint $nextWt
        } else {
            $running += $nextId
            $seen[$nextId] = @{ Fp = (Get-Fingerprint $nextWt); At = $now }
        }
    }

    if ($allExpected.Count -gt 0 -and $done.Count -eq $allExpected.Count) {
        Write-Host "DONE: $($done -join ', ')"
        exit 0
    }

    if (($now - $started).TotalMinutes -ge $TimeoutMinutes) {
        Write-Host "TIME LIMIT ($TimeoutMinutes min). DONE: $($done -join ', ')   RUNNING: $($running -join ', ')"
        exit 4
    }

    Start-Sleep -Seconds $PollSeconds
}
