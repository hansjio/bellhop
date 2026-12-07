# Starts one queued worker task in its own worktree, branch and visible window.
# Usage:  powershell -ExecutionPolicy Bypass -File start_task.ps1 -Task T01 [-Worker <name>] [-Resume]
param(
    [Parameter(Mandatory = $true)][string]$Task,
    [string]$Model = '',
    [string]$Worker = '',
    [string]$Root = '',
    [switch]$Resume
)

$ErrorActionPreference = 'Stop'
$queue = $PSScriptRoot
if (-not $Root) {
    $Root = (Resolve-Path (Join-Path $queue '..\..')).Path
}

. (Join-Path $queue 'settings.ps1')
$settings = Get-KitSettings -Root $Root

$taskFile = Get-ChildItem (Join-Path $queue 'tasks') -Filter "$Task*.md" | Select-Object -First 1
if (-not $taskFile) { throw "No task file matching $Task in $queue\tasks" }

$taskText = Get-Content $taskFile.FullName -Raw

# Determine worker target from parameter, task header, or default to first write worker
$headerWorker = ''
if ($taskText -match '(?m)^-\s*Worker:\s*(.+)$') {
    $headerWorker = $Matches[1].Trim()
}

$targetWorker = if ($Worker) { $Worker } elseif ($headerWorker) { $headerWorker } else { 'write' }

$allWorkers = @(Get-KitWorkers -Settings $settings)
$selectedWorker = $null

foreach ($w in $allWorkers) {
    if ($w.name -ieq $targetWorker) {
        $selectedWorker = $w
        break
    }
}

if (-not $selectedWorker) {
    foreach ($w in $allWorkers) {
        if ($w.kind -ieq $targetWorker) {
            $selectedWorker = $w
            break
        }
    }
}

if (-not $selectedWorker -and $targetWorker -ieq 'manual') {
    $selectedWorker = [PSCustomObject][ordered]@{
        name         = 'manual'
        kind         = 'manual'
        command      = ''
        quotaLogGlob = ''
        quotaPattern = ''
        note         = 'manual'
    }
}

if (-not $selectedWorker) {
    Write-Host "Unknown worker: $targetWorker"
    exit 1
}

$id = $Task.ToLower()
$branch = "$($settings.branchPrefix)$id"
$wt = Get-TaskWorktree -Task $id -Root $Root -Settings $settings

Set-Location $Root
$baseBranch = (git rev-parse --abbrev-ref HEAD).Trim()
if (-not (Test-Path $wt)) {
    git show-ref --verify --quiet "refs/heads/$branch"
    if ($LASTEXITCODE -eq 0) { git worktree add $wt $branch | Out-Null }
    else { git worktree add -b $branch $wt $baseBranch | Out-Null }
}
New-Item -ItemType Directory -Force (Join-Path $wt '.tmp') | Out-Null

# Task file = shared rules + this task
$body = (Get-Content (Join-Path $queue 'COMMON.md') -Raw) + "`n`n" + $taskText
[IO.File]::WriteAllText((Join-Path $wt '.tmp\TASK.md'), $body, (New-Object System.Text.UTF8Encoding($false)))

# Save worker info in worktree .tmp
$workerMeta = [ordered]@{
    name = $selectedWorker.name
    kind = $selectedWorker.kind
}
$workerMetaJson = $workerMeta | ConvertTo-Json -Compress
[IO.File]::WriteAllText((Join-Path $wt '.tmp\worker.json'), $workerMetaJson, (New-Object System.Text.UTF8Encoding($false)))

# Manual worker handling
if ($selectedWorker.kind -eq 'manual') {
    $questionText = $taskText
    if ($taskText -match '(?ms)## Question\s*\r?\n(.*?)(?=(\r?\n## |\Z))') {
        $questionText = $Matches[1].Trim()
    }
    $questionFile = Join-Path $wt '.tmp\QUESTION.md'
    [IO.File]::WriteAllText($questionFile, $questionText, (New-Object System.Text.UTF8Encoding($false)))

    try {
        Start-Process $questionFile -ErrorAction SilentlyContinue
    } catch {}

    Write-Host "Save the answer to .tmp/ANSWER.md in $wt"
    Write-Host "Started $Task in $wt on branch $branch (from $baseBranch)"
    exit 0
}

$needsWeb = $taskText -match '(?m)^- Web:\s*yes'
$webPrep = ''
$webDir = $settings.webDir
if ($needsWeb -and $webDir) {
    $webModulePath = Join-Path $wt (Join-Path $webDir 'node_modules')
    if (-not (Test-Path $webModulePath)) {
        $webInstall = $settings.webInstallCommand
        $webPrep = "Write-Host 'Installing dependencies for this worktree...'; Push-Location '$wt\$webDir'; $webInstall; Pop-Location"
    }
}

# Trust this worktree if trustedWorkspacesJson is configured
$twPath = $settings.trustedWorkspacesJson
if ($twPath -and (Test-Path $twPath)) {
    $raw = Get-Content $twPath -Raw
    if ($raw -notlike "*$($wt.Replace('\','\\'))*") {
        Copy-Item $twPath "$twPath.bak-queue" -Force
        $json = $raw | ConvertFrom-Json
        $json.trustedWorkspaces = @($json.trustedWorkspaces) + $wt
        [IO.File]::WriteAllText($twPath, ($json | ConvertTo-Json -Depth 20), (New-Object System.Text.UTF8Encoding($false)))
    }
}

if ($Resume) {
    & (Join-Path $queue 'close_window.ps1') -Task $Task -Root $Root
    $prompt = if ($settings.resumePrompt) { $settings.resumePrompt } else {
        'Read the task file .tmp/TASK.md in this folder. An earlier session started this task and was cut off before it finished. Its work is in this folder: look at git status, git diff and git log first. Keep what is correct, finish what is missing, run the checks the task names, commit, and write .tmp/REPORT.md as the task file describes.'
    }
} else {
    $prompt = if ($settings.defaultPrompt) { $settings.defaultPrompt } else {
        'Read the task file .tmp/TASK.md in this folder and carry it out exactly, step by step.'
    }
}

$workerName = $selectedWorker.name
$modelArg = if ($Model) { "--model '$Model' " } else { '' }
$cmdLine = $selectedWorker.command
if ($cmdLine) {
    if ($cmdLine -match '\{model\}') { $cmdLine = $cmdLine.Replace('{model}', $Model) }
    if ($cmdLine -match '\{modelArg\}') { $cmdLine = $cmdLine.Replace('{modelArg}', $modelArg) }
    if ($cmdLine -match '\{prompt\}') {
        $cmdLine = $cmdLine.Replace('{prompt}', $prompt)
    } else {
        $cmdLine = "$cmdLine '$prompt'"
    }
} else {
    $cmdLine = "Write-Host 'No workerCommand configured in kit.settings.json'"
}

$launcher = Join-Path $wt '.tmp\launch_task.ps1'
@"
Set-Location '$wt'
`$Host.UI.RawUI.WindowTitle = '$workerName - $Task ($branch)'
$webPrep
$cmdLine
"@ | Set-Content -Path $launcher -Encoding UTF8

# The worker's window opens minimized and does not take the keyboard focus, so it never pulls the
# person at the PC out of what they are doing. Window style 7 = minimized, the active window stays active.
$shell = New-Object -ComObject WScript.Shell
[void]$shell.Run("powershell -NoExit -ExecutionPolicy Bypass -File `"$launcher`"", 7, $false)
Write-Host "Started $Task in $wt on branch $branch (from $baseBranch)"
