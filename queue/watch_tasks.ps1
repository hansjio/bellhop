# Waits for worker tasks. Costs no model usage: the lead starts it in the background and is woken when it exits.
#   exit 0 = every task in -Tasks and -Next wrote .tmp\REPORT.md (or .tmp\ANSWER.md for manual)
#   exit 3 = at least one task looks stuck, or start_task failed
#   exit 4 = time limit reached
#   exit 5 = worker has no usage left
param(
    [string[]]$Tasks = @(),
    [string[]]$Next = @(),
    [string]$Root = '',
    [switch]$KeepWindows,
    [double]$TimeoutMinutes = 0,
    [double]$StallMinutes = 0,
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
$allWorkers = @(Get-KitWorkers -Settings $settings)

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
    $tmpFp = ''
    $tmpDir = Join-Path $wt '.tmp'
    if (Test-Path -LiteralPath $tmpDir) {
        try {
            $di = [System.IO.DirectoryInfo]::new($tmpDir)
            $maxTicks = 0L
            $newestFile = ''
            $newestLen = 0L
            foreach ($fi in $di.EnumerateFiles('*', [System.IO.SearchOption]::AllDirectories)) {
                $ticks = $fi.LastWriteTimeUtc.Ticks
                if ($ticks -gt $maxTicks) {
                    $maxTicks = $ticks
                    $newestFile = $fi.FullName
                    $newestLen = $fi.Length
                }
            }
            if ($maxTicks -gt 0L) {
                $tmpFp = "$newestFile|$maxTicks|$newestLen"
            }
        } catch {}
    }
    return "$head|$status|$stat|$tmpFp"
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

$workerCache = @{}
function Get-WorkerForTask([string]$wt) {
    if ($script:workerCache.ContainsKey($wt)) {
        return $script:workerCache[$wt]
    }
    $workerJsonPath = Join-Path $wt '.tmp\worker.json'
    if (Test-Path $workerJsonPath) {
        try {
            $raw = Get-Content -LiteralPath $workerJsonPath -Raw
            $wj = $raw | ConvertFrom-Json
            if ($wj.name) {
                foreach ($w in $script:allWorkers) {
                    if ($w.name -ieq $wj.name) {
                        $script:workerCache[$wt] = $w
                        return $w
                    }
                }
                $res = [PSCustomObject][ordered]@{
                    name         = [string]$wj.name
                    kind         = if ($wj.kind) { [string]$wj.kind } else { 'write' }
                    command      = ''
                    quotaLogGlob = [string]$script:settings.quotaLogGlob
                    quotaPattern = [string]$script:settings.quotaPattern
                    note         = ''
                }
                $script:workerCache[$wt] = $res
                return $res
            }
        } catch {}
    }
    $res = if ($script:allWorkers.Count -gt 0) { $script:allWorkers[0] } else { $null }
    $script:workerCache[$wt] = $res
    return $res
}

function Find-NextWorkerOfSameKind([PSCustomObject]$currentWorker) {
    if (-not $currentWorker) { return $null }
    $currentKind = $currentWorker.kind
    $foundCurrent = $false
    foreach ($w in $script:allWorkers) {
        if (-not $foundCurrent) {
            if ($w.name -ieq $currentWorker.name) {
                $foundCurrent = $true
            }
        } else {
            if ($w.kind -ieq $currentKind) {
                return $w
            }
        }
    }
    return $null
}

$checkQuota = $false
foreach ($w in $allWorkers) {
    if ($w.quotaLogGlob -and $w.quotaPattern) {
        $checkQuota = $true
        break
    }
}
if ($settings.quotaLogGlob -and $settings.quotaPattern) {
    $checkQuota = $true
}

$logOffsets = @{}

# Pre-populate log offsets if quota checking is active
if ($checkQuota) {
    foreach ($t in $allExpected) {
        $wt = Get-TaskWorktree -Task $t -Root $Root -Settings $settings
        if (Test-Path $wt) {
            $w = Get-WorkerForTask $wt
            $glob = if ($w -and $w.quotaLogGlob) { $w.quotaLogGlob } else { $settings.quotaLogGlob }
            if ($glob) {
                Get-ChildItem -Path (Join-Path $wt $glob) -File -ErrorAction SilentlyContinue | ForEach-Object {
                    $logOffsets[$_.FullName] = $_.Length
                }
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

        $currentWorker = Get-WorkerForTask $wt
        $isManual = ($currentWorker -and $currentWorker.kind -eq 'manual') -or (Test-Path (Join-Path $wt '.tmp\QUESTION.md'))

        # Check worker log for quota exhaustion if enabled
        if ($checkQuota) {
            $glob = if ($currentWorker -and $currentWorker.quotaLogGlob) { $currentWorker.quotaLogGlob } else { $settings.quotaLogGlob }
            $pattern = if ($currentWorker -and $currentWorker.quotaPattern) { $currentWorker.quotaPattern } else { $settings.quotaPattern }

            if ($glob -and $pattern) {
                $logFiles = @(Get-ChildItem -Path (Join-Path $wt $glob) -File -ErrorAction SilentlyContinue)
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
                            if ($line -match $pattern) {
                                $sanitized = Sanitize-LogLine $line
                                Write-Host $sanitized
                                $nextWorker = Find-NextWorkerOfSameKind $currentWorker
                                $activeTaskIds = @($watched | Where-Object { $_ -notin $done }) -join ', '
                                if (-not $activeTaskIds) { $activeTaskIds = $t }
                                if ($nextWorker) {
                                    Write-Host "Task IDs: $activeTaskIds. Next worker: $($nextWorker.name)"
                                } else {
                                    Write-Host "Task IDs: $activeTaskIds. Next worker: none"
                                }
                                exit 5
                            }
                        }
                    }
                }
            }
        }

        $reportFile = Join-Path $wt '.tmp\REPORT.md'
        $answerFile = Join-Path $wt '.tmp\ANSWER.md'
        $isDone = (Test-Path $reportFile) -or ($isManual -and (Test-Path $answerFile))

        if ($isDone) {
            $done += $t
            $fp = Get-Fingerprint $wt
            if ($reportFp.ContainsKey($t)) {
                if ($reportFp[$t] -eq $fp) {
                    if (-not $KeepWindows -and -not $isManual -and -not $closedWindows.ContainsKey($t)) {
                        $closeScript = Join-Path $queue 'close_window.ps1'
                        & $closeScript -Task $t -Root $Root -Worktree $wt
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

        # Running task
        if ($isManual) {
            # Manual tasks are never reported stuck
            $running += $t
            continue
        }

        $fp = Get-Fingerprint $wt
        if (-not $seen.ContainsKey($t) -or $seen[$t].Fp -ne $fp) {
            $seen[$t] = @{ Fp = $fp; At = $now }
        }
        $idle = ($now - $seen[$t].At).TotalMinutes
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

    # Start queued tasks from -Next if running < MaxRunning (0 or less: no cap)
    while (($MaxRunning -le 0 -or $running.Count -lt $MaxRunning) -and $nextQueue.Count -gt 0) {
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
        $nextWorker = Get-WorkerForTask $nextWt
        $nextIsManual = ($nextWorker -and $nextWorker.kind -eq 'manual') -or (Test-Path (Join-Path $nextWt '.tmp\QUESTION.md'))
        $nextAnswer = Join-Path $nextWt '.tmp\ANSWER.md'
        $nextDone = (Test-Path $nextReport) -or ($nextIsManual -and (Test-Path $nextAnswer))

        if ($nextDone) {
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
