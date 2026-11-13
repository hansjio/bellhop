# Settings reader and defaults for the lead-worker queue kit.
# All scripts dot-source this file.
$ErrorActionPreference = 'Stop'

function Get-KitSettings {
    param(
        [string]$Root = '',
        [string]$SettingsPath = ''
    )

    $defaults = [ordered]@{
        workerName            = 'Worker'
        workerCommand         = ''
        branchPrefix          = 'task/'
        worktreeRoot          = '.worktrees'
        pythonTestCommand     = 'pytest'
        webDir                = 'web'
        webCheckCommands      = @('npm test', 'npx tsc --noEmit', 'npm run lint')
        webInstallCommand     = 'npm ci --prefer-offline --no-audit --no-fund'
        protectedPathPattern  = '^(AGENTS\.md|CLAUDE\.md|AGENT_STATUS\.md|\.codex/|\.agents/|\.gitignore|\.ignore|package(-lock)?\.json|tsconfig\.json|requirements.*\.txt|pyproject\.toml)|(^|/)\.env|\.(db|sqlite)$'
        badPatterns           = [ordered]@{
            'check weakened (skip/xfail/only)'   = 'pytest\.mark\.skip|pytest\.skip\(|xfail|\b(it|test|describe)\.(only|skip)\('
            'type or lint check silenced'        = 'ignoreBuildErrors|@ts-ignore|@ts-expect-error|eslint-disable|# type: ignore|# noqa'
            'AI credit'                          = 'Co-Authored-By|Generated with'
            'placeholder or invented value'      = 'TODO|FIXME|placeholder value'
        }
        maxRunning            = 0
        stallMinutes          = 25
        timeoutMinutes        = 120
        pollSeconds           = 60
        trustedWorkspacesJson = ''
        defaultPrompt         = 'Read the task file .tmp/TASK.md in this folder and carry it out exactly, step by step.'
        resumePrompt          = 'Read the task file .tmp/TASK.md in this folder. An earlier session started this task and was cut off before it finished. Its work is in this folder: look at git status, git diff and git log first. Keep what is correct, finish what is missing, run the checks the task names, commit, and write .tmp/REPORT.md as the task file describes.'
        quotaLogGlob          = ''
        quotaPattern          = ''
        fullTestCommand       = 'pytest'
        webBuildCommand       = ''
        leadModels            = @()
        sensitiveAreas        = @()
        workers               = @()
    }

    if (-not $SettingsPath) {
        $candidates = @(
            (Join-Path $PSScriptRoot 'kit.settings.json')
        )
        if ($Root) {
            $candidates += (Join-Path $Root '.agents\queue\kit.settings.json')
            $candidates += (Join-Path $Root 'queue\kit.settings.json')
            $candidates += (Join-Path $Root 'kit.settings.json')
        }
        foreach ($c in $candidates) {
            if (Test-Path -LiteralPath $c -PathType Leaf) {
                $SettingsPath = (Resolve-Path -LiteralPath $c).Path
                break
            }
        }
    }

    $settings = [ordered]@{}
    foreach ($k in $defaults.Keys) {
        $settings[$k] = $defaults[$k]
    }

    if ($SettingsPath -and (Test-Path -LiteralPath $SettingsPath -PathType Leaf)) {
        try {
            $raw = Get-Content -LiteralPath $SettingsPath -Raw -ErrorAction Stop
            if ($raw.Trim()) {
                $json = $raw | ConvertFrom-Json
                foreach ($prop in $json.psobject.Properties) {
                    $key = $prop.Name
                    $val = $prop.Value
                    if ($key -eq 'badPatterns' -and $val) {
                        $bp = [ordered]@{}
                        foreach ($p in $val.psobject.Properties) {
                            $bp[$p.Name] = [string]$p.Value
                        }
                        $settings[$key] = $bp
                    } elseif ($key -eq 'webCheckCommands' -and $val) {
                        $settings[$key] = @($val | ForEach-Object { [string]$_ })
                    } elseif ($key -eq 'sensitiveAreas' -and $val) {
                        $settings[$key] = @($val | ForEach-Object { [string]$_ })
                    } elseif ($key -eq 'leadModels' -and $val) {
                        $settings[$key] = @($val)
                    } elseif ($key -eq 'workers' -and $val) {
                        $settings[$key] = @($val)
                    } else {
                        $settings[$key] = $val
                    }
                }
            }
        } catch {
            Write-Warning "Could not read settings from $SettingsPath. Using defaults."
        }
    }

    return [PSCustomObject]$settings
}

function Get-KitWorkers {
    param(
        [PSCustomObject]$Settings
    )

    $workers = @()
    if ($Settings.workers -and @($Settings.workers).Count -gt 0) {
        foreach ($w in $Settings.workers) {
            $workers += [PSCustomObject][ordered]@{
                name         = [string]$w.name
                kind         = if ($w.kind) { [string]$w.kind } else { 'write' }
                command      = if ($w.command) { [string]$w.command } else { '' }
                quotaLogGlob = if ($w.quotaLogGlob) { [string]$w.quotaLogGlob } else { [string]$Settings.quotaLogGlob }
                quotaPattern = if ($w.quotaPattern) { [string]$w.quotaPattern } else { [string]$Settings.quotaPattern }
                note         = if ($w.note) { [string]$w.note } else { '' }
            }
        }
    } else {
        $workers += [PSCustomObject][ordered]@{
            name         = if ($Settings.workerName) { [string]$Settings.workerName } else { 'Worker' }
            kind         = 'write'
            command      = if ($Settings.workerCommand) { [string]$Settings.workerCommand } else { '' }
            quotaLogGlob = [string]$Settings.quotaLogGlob
            quotaPattern = [string]$Settings.quotaPattern
            note         = ''
        }
    }
    return $workers
}

function Get-TaskWorktree {
    param(
        [Parameter(Mandatory = $true)][string]$Task,
        [Parameter(Mandatory = $true)][string]$Root,
        [PSCustomObject]$Settings = $null
    )

    if (-not $Settings) {
        $Settings = Get-KitSettings -Root $Root
    }

    $id = $Task.ToLower()
    $wtRoot = $Settings.worktreeRoot
    if ([System.IO.Path]::IsPathRooted($wtRoot)) {
        return (Join-Path $wtRoot $id)
    } else {
        return (Join-Path (Join-Path $Root $wtRoot) $id)
    }
}
