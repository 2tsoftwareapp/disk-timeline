# Installs the setup, tries the program the way a person would, and uninstalls it. Made for the build server:
# it changes the account it runs in.
$ErrorActionPreference = 'Stop'
$out = "$PWD\target\check"
New-Item -ItemType Directory -Force $out | Out-Null
$app = "$env:LOCALAPPDATA\Programs\Disk Timeline\disk-timeline.exe"

function Assert($ok, $what) { if (-not $ok) { throw "Failed: $what" }; Write-Host "ok  $what" }
function Fill($path, $mb) {
    New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null
    [IO.File]::WriteAllBytes($path, [byte[]]::new($mb * 1MB))
}
function Capture($name) {
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $area = [Windows.Forms.SystemInformation]::VirtualScreen
    $image = [Drawing.Bitmap]::new($area.Width, $area.Height)
    [Drawing.Graphics]::FromImage($image).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
    $image.Save("$out\$name.png")
}

$setup = Start-Process target\Disk-Timeline-Setup.exe '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru
Assert ($setup.ExitCode -eq 0) 'the setup runs without administrator rights'
Assert (Test-Path $app) 'the program is installed'
Assert (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Disk Timeline.lnk") 'it is in the Start menu'

# A folder with something in it, then more.
$root = "$env:USERPROFILE\Demo"
Fill "$root\Projects\web\node_modules\bundle.js" 40
Fill "$root\Videos\holiday.mp4" 60
Fill "$root\Documents\report, final.pdf" 5
$env:DISK_TIMELINE_DB = "$env:RUNNER_TEMP\demo\db.sqlite"
$env:DISK_TIMELINE_ROOT = $root
# Piped, so PowerShell waits for a program that has windows.
& $app scan $root | Out-Host
Assert ($LASTEXITCODE -eq 0) 'the first scan'
Fill "$root\Projects\web\node_modules\cache.bin" 120
Fill "$root\Downloads\installer.iso" 80
& $app scan $root | Out-Host
Assert ($LASTEXITCODE -eq 0) 'the second scan'
$csv = & $app export --format csv $root | Out-String
Write-Host $csv
Assert ($csv -match 'node_modules') 'the export names what grew'
Assert ($csv -notmatch '\\\\\?\\') 'paths read as people write them'

$window = Start-Process $app -PassThru
Start-Sleep 12
$window.Refresh()
Assert (-not $window.HasExited) 'the window stays open'
Assert ($window.MainWindowTitle -eq 'Disk Timeline') "the window has its title, not '$($window.MainWindowTitle)'"
Capture 'window'
Add-Type 'using System; using System.Runtime.InteropServices; public struct Box { public int L, T, R, B; }
public static class Native { [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Box box); }'
$box = [Box]::new()
[Native]::GetWindowRect($window.MainWindowHandle, [ref]$box) | Out-Null
$free = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
# The borders are invisible and reach a few pixels outside.
Assert ($box.L -ge -8 -and $box.T -ge 0 -and $box.R -le $free.Right + 8 -and $box.B -le $free.Bottom + 8) "the window is inside the screen: $($box.L), $($box.T) to $($box.R), $($box.B) of $free"
$window.CloseMainWindow() | Out-Null
Start-Sleep 3
$window.Refresh()
Assert (-not $window.HasExited) 'the icon stays when the window closes'

$remove = Start-Process "$env:LOCALAPPDATA\Programs\Disk Timeline\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru
Assert ($remove.ExitCode -eq 0) 'the uninstaller runs'
Start-Sleep 3
Assert (-not (Test-Path $app)) 'the program is gone'
Assert ($window.HasExited) 'and no longer runs'
Assert (Test-Path $env:DISK_TIMELINE_DB) 'the scans are still there'
