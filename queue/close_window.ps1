# Closes a task's worker window and child processes safely.
# Usage: powershell -ExecutionPolicy Bypass -File close_window.ps1 -Task T01 [-Root <path>]
param(
    [Parameter(Mandatory = $true)][string]$Task,
    [string]$Root = ''
)

$ErrorActionPreference = 'Stop'
if (-not $Root) {
    $Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
}

. (Join-Path $PSScriptRoot 'settings.ps1')
$settings = Get-KitSettings -Root $Root
$id = $Task.ToLower()
$wt = Get-TaskWorktree -Task $id -Root $Root -Settings $settings

# Launcher path unique to this worktree
$launcher = Join-Path $wt '.tmp\launch_task.ps1'
$launcherNormalized = $launcher.Replace('/', '\')
$launcherForward = $launcher.Replace('\', '/')

Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
    Where-Object {
        $_.Name -eq 'powershell.exe' -and (
            $_.CommandLine -like "*$launcherNormalized*" -or
            $_.CommandLine -like "*$launcherForward*"
        )
    } | ForEach-Object {
        $procId = $_.ProcessId
        Get-CimInstance Win32_Process -Filter "ParentProcessId=$procId" -ErrorAction SilentlyContinue |
            ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
        Stop-Process -Id $procId -Force -ErrorAction SilentlyContinue
    }
