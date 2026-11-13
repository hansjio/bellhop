# Installs the lead-worker kit into a target Git repository.
# Usage: powershell -ExecutionPolicy Bypass -File install.ps1 -Project <path>
param(
    [Parameter(Mandatory = $true)][string]$Project
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $Project -PathType Container)) {
    Write-Host "Refused: '$Project' does not exist or is not a directory."
    exit 1
}

$resolvedProject = (Resolve-Path -LiteralPath $Project).Path

# Verify target is a Git repository
$isGit = $false
if (Test-Path -LiteralPath (Join-Path $resolvedProject '.git')) {
    $isGit = $true
} else {
    $gitCheck = & git -C $resolvedProject rev-parse --is-inside-work-tree 2>$null
    if ($LASTEXITCODE -eq 0 -and $gitCheck -eq 'true') {
        $isGit = $true
    }
}

if (-not $isGit) {
    Write-Host "Refused: '$resolvedProject' is not a Git repository."
    exit 1
}

$kitRoot = $PSScriptRoot
$srcQueue = Join-Path $kitRoot 'queue'
$dstQueue = Join-Path $resolvedProject '.agents\queue'
$dstTasks = Join-Path $dstQueue 'tasks'
$dstSettings = Join-Path $dstQueue 'kit.settings.json'

if (-not (Test-Path -LiteralPath $dstQueue)) {
    New-Item -ItemType Directory -Force -Path $dstQueue | Out-Null
}

# 1. Existing tasks folder is never touched
if (Test-Path -LiteralPath $dstTasks) {
    Write-Host "kept (already exists): .agents/queue/tasks"
} else {
    New-Item -ItemType Directory -Force -Path $dstTasks | Out-Null
    $srcKeep = Join-Path $srcQueue 'tasks\.gitkeep'
    $dstKeep = Join-Path $dstTasks '.gitkeep'
    if (Test-Path -LiteralPath $srcKeep) {
        Copy-Item -LiteralPath $srcKeep -Destination $dstKeep -Force
        Write-Host "copied: .agents/queue/tasks/.gitkeep"
    }
}

# 2. Existing kit.settings.json is never touched; copies kit.settings.example.json when none exists
if (Test-Path -LiteralPath $dstSettings) {
    Write-Host "kept (already exists): .agents/queue/kit.settings.json"
} else {
    $srcExample = Join-Path $srcQueue 'kit.settings.example.json'
    Copy-Item -LiteralPath $srcExample -Destination $dstSettings -Force
    Write-Host "copied: .agents/queue/kit.settings.json"
}

# 3. Copy/replace script and markdown files in queue
$queueFiles = @(
    'roles.ps1',
    'start_task.ps1',
    'review_task.ps1',
    'watch_tasks.ps1',
    'check_round.ps1',
    'remove_task.ps1',
    'close_window.ps1',
    'settings.ps1',
    'kit.settings.example.json',
    'COMMON.md',
    'TEMPLATE.md',
    'README.md'
)

foreach ($fname in $queueFiles) {
    $srcFile = Join-Path $srcQueue $fname
    $dstFile = Join-Path $dstQueue $fname
    $rel = ".agents/queue/$fname"
    if (-not (Test-Path -LiteralPath $srcFile)) { continue }

    if (Test-Path -LiteralPath $dstFile) {
        Copy-Item -LiteralPath $srcFile -Destination $dstFile -Force
        Write-Host "replaced: $rel"
    } else {
        Copy-Item -LiteralPath $srcFile -Destination $dstFile -Force
        Write-Host "copied: $rel"
    }
}

# 4. Templates: copy only when destination does not exist
$templates = @(
    @{ Src = 'CLAUDE.md';        Dst = 'CLAUDE.md' },
    @{ Src = 'AGENTS.md';        Dst = 'AGENTS.md' },
    @{ Src = 'AGENT_STATUS.md';  Dst = 'AGENT_STATUS.md' },
    @{ Src = 'COORDINATION.md';  Dst = '.codex/COORDINATION.md' },
    @{ Src = 'WORK_LOG.md';      Dst = 'docs/WORK_LOG.md' }
)

$srcTemplates = Join-Path $kitRoot 'templates'

foreach ($t in $templates) {
    $srcFile = Join-Path $srcTemplates $t.Src
    $dstRel = $t.Dst
    $dstFile = Join-Path $resolvedProject ($dstRel.Replace('/', '\'))

    if (Test-Path -LiteralPath $dstFile) {
        Write-Host "kept (already exists): $dstRel"
    } else {
        $parent = Split-Path -Parent $dstFile
        if (-not (Test-Path -LiteralPath $parent)) {
            New-Item -ItemType Directory -Force -Path $parent | Out-Null
        }
        if ($t.Src -eq 'AGENT_STATUS.md') {
            $rawStatus = Get-Content -LiteralPath $srcFile -Raw
            try {
                $rolesScript = Join-Path $dstQueue 'roles.ps1'
                if (Test-Path -LiteralPath $rolesScript) {
                    $rolesOut = & powershell -NoProfile -ExecutionPolicy Bypass -File $rolesScript -Root $resolvedProject -Json 2>$null
                    if ($rolesOut) {
                        $rolesData = $rolesOut | ConvertFrom-Json
                        if ($rolesData) {
                            if ($rolesData.Design) {
                                $rawStatus = $rawStatus.Replace('| Design | | Active | |', "| Design | $($rolesData.Design) | Active | |")
                            }
                            if ($rolesData.Routine) {
                                $rawStatus = $rawStatus.Replace('| Routine | | Standby | |', "| Routine | $($rolesData.Routine) | Standby | |")
                            }
                            if ($rolesData.Rescue) {
                                $rawStatus = $rawStatus.Replace('| Rescue | | Standby | |', "| Rescue | $($rolesData.Rescue) | Standby | |")
                            }
                            if ($rolesData.workers -and @($rolesData.workers).Count -gt 0) {
                                $wnames = ($rolesData.workers | ForEach-Object { $_.name }) -join ', '
                                $rawStatus = $rawStatus.Replace('| Worker | | Available | |', "| Worker | $wnames | Available | |")
                            }
                        }
                    }
                }
            } catch {}
            [IO.File]::WriteAllText($dstFile, $rawStatus, (New-Object System.Text.UTF8Encoding($false)))
        } else {
            Copy-Item -LiteralPath $srcFile -Destination $dstFile -Force
        }
        Write-Host "copied: $dstRel"
    }
}

# 5. Discovery files: copy only when destination does not exist
$discoveryFiles = @(
    @{ Src = 'DISCOVERY.md'; Dst = '.codex/DISCOVERY.md' },
    @{ Src = 'QUESTIONS.md'; Dst = '.codex/QUESTIONS.md' },
    @{ Src = 'SCOPE.md';     Dst = 'docs/SCOPE.md' }
)

$srcDiscovery = Join-Path $kitRoot 'discovery'
foreach ($d in $discoveryFiles) {
    $srcFile = Join-Path $srcDiscovery $d.Src
    $dstRel = $d.Dst
    $dstFile = Join-Path $resolvedProject ($dstRel.Replace('/', '\'))

    if (Test-Path -LiteralPath $dstFile) {
        Write-Host "kept (already exists): $dstRel"
    } else {
        $parent = Split-Path -Parent $dstFile
        if (-not (Test-Path -LiteralPath $parent)) {
            New-Item -ItemType Directory -Force -Path $parent | Out-Null
        }
        Copy-Item -LiteralPath $srcFile -Destination $dstFile -Force
        Write-Host "copied: $dstRel"
    }
}
