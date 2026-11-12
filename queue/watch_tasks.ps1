# Waits for worker tasks. Costs no model usage: the lead starts it in the background and is woken when it exits.
#   exit 0 = every task in -Tasks and -Next wrote .tmp\REPORT.md
#   exit 3 = at least one task looks stuck, or start_task failed
#   exit 4 = time limit reached
#   exit 5 = worker has no usage left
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

function Sanitize-LogLine([string]$line) {
    # Remove email addresses
    $s = [regex]::Replace($line, '\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b', '')
    # Remove key patterns
    $s = [regex]::Replace($s, '\b(sk-[A-Za-z0-9_-]{10,}|key-[A-Za-z0-9_-]{10,}|AIza[0-9A-Za-z-_]{35})\b', '')
    $s = [regex]::Replace($s, '(?i)(key|token|secret|password|bearer|auth)\s*[:=]\s*\S+', '')
    $s = [regex]::Replace($s, '\b[A-Za-z0-9_-]{24,}\b', '')
    $s = [regex]::Replace($s, '\s{2,}', ' ')
    return $s.Trim()
}

$checkQuota = [bool]($settings.quotaLogGlob -and $settings.quotaPattern)
$logOffsets = @{}

if ($checkQuota) {
    foreach ($t in $allExpected) {
        $wt = Get-TaskWorktree -Task $t -Root $Root -Settings $settings
        if (Test-Path $wt) {
            Get-ChildItem -Path (Join-Path $wt $settings.quotaLogGlob) -File -ErrorAction SilentlyContinue | ForEach-Object {
                $logOffsets[$_.FullName] = $_.Length
            }
        }
    }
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

        # Check worker log for quota exhaustion
        if ($checkQuota) {
            $logFiles = @(Get-ChildItem -Path (Join-Path $wt $settings.quotaLogGlob) -File -ErrorAction SilentlyContinue)
            foreach ($f in $logFiles) {
                $offset = if ($logOffsets.ContainsKey($f.FullName)) { $logOffsets[$f.FullName] } else { 0L }
                $currentLen = $f.Length
                if ($currentLen -gt $offset) {
                    $fs = [System.IO.File]::Open($f.FullName, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
                    try {
                        $fs.Seek($offset, [System.IO.SeekOrigin]::Begin) | Out-Null
                        $bytesToRead = [int]($currentLen - $offset)
                        $buffer = New-Object byte[] $bytesToRead
                        $bytesRead = $fs.Read($buffer, 0, $bytesToRead)
                        $newText = [System.Text.Encoding]::UTF8.GetString($buffer, 0, $bytesRead)
                    } finally {
                        $fs.Close()
                    }
                    $logOffsets[$f.FullName] = $offset + $bytesRead
                    $newLines = $newText -split "`r?`n"
                    foreach ($line in $newLines) {
                        if ($line -match $settings.quotaPattern) {
                            $sanitized = Sanitize-LogLine $line
                            Write-Host $sanitized
                            exit 5
                        }
                    }
                }
            }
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
