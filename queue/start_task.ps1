# Starts one queued worker task in its own worktree, branch and visible window.
# Usage:  powershell -ExecutionPolicy Bypass -File start_task.ps1 -Task T01
param(
    [Parameter(Mandatory = $true)][string]$Task,
    [string]$Model = '',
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
$taskText = Get-Content $taskFile.FullName -Raw
$body = (Get-Content (Join-Path $queue 'COMMON.md') -Raw) + "`n`n" + $taskText
[IO.File]::WriteAllText((Join-Path $wt '.tmp\TASK.md'), $body, (New-Object System.Text.UTF8Encoding($false)))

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

$workerName = $settings.workerName
$modelArg = if ($Model) { "--model '$Model' " } else { '' }
$cmdLine = $settings.workerCommand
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

Start-Process powershell -ArgumentList '-NoExit', '-ExecutionPolicy', 'Bypass', '-File', $launcher
Write-Host "Started $Task in $wt on branch $branch (from $baseBranch)"
