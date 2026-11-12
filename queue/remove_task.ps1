# Removes a finished task's worktree safely, and its branch if it was merged.
# Usage: powershell -ExecutionPolicy Bypass -File remove_task.ps1 -Task T01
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
$branch = "$($settings.branchPrefix)$id"
$wt = Get-TaskWorktree -Task $id -Root $Root -Settings $settings
Set-Location $Root

# Close the window using close_window.ps1
& (Join-Path $PSScriptRoot 'close_window.ps1') -Task $Task -Root $Root

if (Test-Path $wt) {
    # Check if web node_modules is a junction/link before removing
    $webDir = $settings.webDir
    if ($webDir) {
        $nm = Join-Path $wt (Join-Path $webDir 'node_modules')
        if (Test-Path $nm) {
            $item = Get-Item $nm -Force
            if ($item.LinkType) { cmd /c rmdir "$nm" | Out-Null }
        }
    }
    git worktree remove --force $wt
    if ($LASTEXITCODE -ne 0) { Write-Host "Could not remove $wt (a file may be open). Close its window and retry."; exit 1 }
}
git worktree prune
git branch -d $branch 2>$null
if ($LASTEXITCODE -eq 0) { Write-Host "Removed worktree and merged branch $branch." }
else { Write-Host "Removed worktree. Branch $branch kept (not merged, or already gone)." }
