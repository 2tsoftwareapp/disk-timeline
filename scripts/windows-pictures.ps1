# Draws the main screens into target\pictures. It needs the debug build: a release build has no --snap, and
# would open its window and wait.
$ErrorActionPreference = 'Stop'
$out = "$PWD\target\pictures"
New-Item -ItemType Directory -Force $out | Out-Null
$app = "$PWD\target\debug\disk-timeline.exe"
$root = "$env:TEMP\Pictures demo"
$env:DISK_TIMELINE_DB = "$env:TEMP\pictures\db.sqlite"
$env:DISK_TIMELINE_ROOT = $root

function Fill($path, $mb) {
    New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null
    [IO.File]::WriteAllBytes($path, [byte[]]::new($mb * 1MB))
}
function Scan { & $app scan $root | Out-Host; if ($LASTEXITCODE) { throw 'the scan failed' } }

$failed = @()
function Picture($scene) {
    $arguments = "--snap `"$out\$scene.png`" --at 2 --size 960x760"
    if ($scene -ne 'plain') { $arguments += " --scene $scene" }
    $run = Start-Process $app $arguments -PassThru -RedirectStandardError "$out\$scene.log"
    if (-not $run.WaitForExit(60000)) { $run.Kill() }
    if (Test-Path "$out\$scene.png") { Write-Host "ok  $scene" }
    else { $script:failed += $scene; Write-Host "Failed: $scene"; Get-Content "$out\$scene.log" | Out-Host }
}

Fill "$root\Projects\web\node_modules\bundle.js" 40
Fill "$root\Videos\holiday.mp4" 60
Fill "$root\Documents\report, final.pdf" 5
Scan
# Gone once there are two scans to compare.
Picture 'guide'
Fill "$root\Projects\web\node_modules\cache.bin" 120
Fill "$root\Downloads\installer.iso" 80
Scan
foreach ($scene in 'plain', 'map', 'hot', 'choose', 'files', 'types', 'history', 'overview', 'settings', 'menu') { Picture $scene }

if ($failed) { throw "No picture of: $($failed -join ', ')" }
