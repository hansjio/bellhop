# Prints roles by model rank and workers in fallback order.
# Usage: powershell -ExecutionPolicy Bypass -File queue\roles.ps1 [-Json] [-Root <path>]
param(
    [string]$Root = '',
    [string]$SettingsPath = '',
    [switch]$Json
)

$ErrorActionPreference = 'Stop'
$queue = $PSScriptRoot
if (-not $Root) {
    $Root = (Resolve-Path (Join-Path $queue '..\..')).Path
}

. (Join-Path $queue 'settings.ps1')
$settings = Get-KitSettings -Root $Root -SettingsPath $SettingsPath

$leadModels = @($settings.leadModels)
$count = $leadModels.Count
$designModel = $null
$routineModel = $null
$rescueModel = $null

if ($count -eq 0) {
    $designStr = 'none configured'
    $routineStr = 'none configured'
    $rescueStr = 'none configured'
} elseif ($count -eq 1) {
    $name = [string]$leadModels[0].name
    $designStr = $name
    $routineStr = $name
    $rescueStr = $name
    $designModel = $name
    $routineModel = $name
    $rescueModel = $name
} elseif ($count -eq 2) {
    $name1 = [string]$leadModels[0].name
    $name2 = [string]$leadModels[1].name
    $designStr = $name1
    $routineStr = $name2
    $rescueStr = $name2
    $designModel = $name1
    $routineModel = $name2
    $rescueModel = $name2
} else {
    $name1 = [string]$leadModels[0].name
    $name2 = [string]$leadModels[1].name
    $name3 = [string]$leadModels[2].name
    $designStr = $name1
    $routineStr = $name2
    $rescueStr = $name3
    $designModel = $name1
    $routineModel = $name2
    $rescueModel = $name3
}

$allWorkers = @(Get-KitWorkers -Settings $settings)
$workerList = @()
$order = 1
foreach ($w in $allWorkers) {
    $workerList += [PSCustomObject][ordered]@{
        name  = $w.name
        kind  = $w.kind
        order = $order
    }
    $order++
}

if ($Json) {
    $outObj = [ordered]@{
        Design  = $designModel
        Routine = $routineModel
        Rescue  = $rescueModel
        roles   = [ordered]@{
            Design  = $designModel
            Routine = $routineModel
            Rescue  = $rescueModel
        }
        workers = $workerList
    }
    $outObj | ConvertTo-Json -Depth 5
} else {
    Write-Host "Design: $designStr"
    Write-Host "Routine: $routineStr"
    Write-Host "Rescue: $rescueStr"
    foreach ($w in $workerList) {
        Write-Host "Worker $($w.order) ($($w.kind)): $($w.name)"
    }
}
