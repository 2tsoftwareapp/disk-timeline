# Installs the setup, tries the program the way a person would, and uninstalls it. Made for the build server:
# it changes the account it runs in.
param(
    [string]$Setup = 'target\Disk-Timeline-Setup.exe',
    [string]$Title = 'Disk Timeline',
    [string]$Over
)

$ErrorActionPreference = 'Stop'
$out = "$PWD\target\check"
New-Item -ItemType Directory -Force $out | Out-Null
$app = "$env:LOCALAPPDATA\Programs\Disk Timeline\disk-timeline.exe"
$shortcut = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Disk Timeline.lnk"

function Assert($ok, $what) { if (-not $ok) { throw "Failed: $what" }; Write-Host "ok  $what" }
function Install-Setup($path) {
    $file = (Resolve-Path -LiteralPath $path).ProviderPath
    $install = Start-Process -FilePath $file -ArgumentList '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait -PassThru
    Assert ($install.ExitCode -eq 0) "the setup runs without administrator rights ($path)"
}
function Get-AppEntry {
    foreach ($key in @(
        'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall',
        'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall',
        'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall'
    )) {
        $entry = "$key\com.2tsoftwareapp.disk-timeline_is1"
        if (Test-Path -LiteralPath $entry) { Get-ItemProperty -LiteralPath $entry }
    }
}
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

if ($Over) { Install-Setup $Over } else { Install-Setup $Setup }
Assert (Test-Path $app) 'the program is installed'
Assert (Test-Path $shortcut) 'it is in the Start menu'

# A folder with something in it, then more.
$root = "$env:USERPROFILE\Demo"
if ($Over) { $root = Join-Path $root ([guid]::NewGuid().ToString()) }
Fill "$root\Projects\web\node_modules\bundle.js" 40
Fill "$root\Videos\holiday.mp4" 60
Fill "$root\Documents\report, final.pdf" 5
$env:DISK_TIMELINE_DB = "$env:RUNNER_TEMP\demo\db.sqlite"
$env:DISK_TIMELINE_ROOT = $root
# Piped, so PowerShell waits for a program that has windows.
& $app scan $root | Out-Host
Assert ($LASTEXITCODE -eq 0) 'the first scan'
if ($Over) {
    $before = @(Get-AppEntry)
    Assert ($before.Count -eq 1 -and $before[0].InstallLocation) 'the earlier setup has one Apps entry with an install folder'

    Install-Setup $Setup
    $after = @(Get-AppEntry)
    Assert ($after.Count -eq 1) 'the upgrade has exactly one Apps entry for the AppId'
    $displayName = $after[0].DisplayName
    Assert ($displayName -eq $Title -or
            ($Title -eq 'Disk Timeline' -and $displayName -eq "$Title $($after[0].DisplayVersion)")) 'the Apps entry shows the new title'
    $folder = Split-Path $app
    Assert ($before[0].InstallLocation.TrimEnd('\') -eq $folder -and
            $after[0].InstallLocation -and $after[0].InstallLocation.TrimEnd('\') -eq $folder -and
            (Test-Path $app)) 'the upgrade uses the same install folder'

    $shell = New-Object -ComObject WScript.Shell
    $programs = [Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('CommonPrograms')
    $links = @(Get-ChildItem -LiteralPath $programs -Filter '*.lnk' -File -Recurse | Where-Object {
        $shell.CreateShortcut($_.FullName).TargetPath -eq $app
    })
    Assert ($links.Count -eq 1 -and $links[0].FullName -eq $shortcut) 'the upgrade keeps exactly one Start menu shortcut'

    Fill "$root\Projects\web\node_modules\bundle.js" 80
}
Fill "$root\Projects\web\node_modules\cache.bin" 120
Fill "$root\Downloads\installer.iso" 80
& $app scan $root | Out-Host
Assert ($LASTEXITCODE -eq 0) 'the second scan'
$csv = & $app export --format csv $root | Out-String
Write-Host $csv
Assert ($csv -match 'node_modules') 'the export names what grew'
Assert ($csv -notmatch '\\\\\?\\') 'paths read as people write them'

if ($Over) {
    $history = @($csv | ConvertFrom-Csv | Where-Object {
        $_.kind -eq 'file' -and $_.path -eq "$root\Projects\web\node_modules\bundle.js"
    })
    Assert ($history.Count -eq 1 -and $history[0].before_bytes -eq (40MB) -and
            $history[0].after_bytes -eq (80MB)) 'the export compares the earlier scan to the scan after upgrading'
}

$window = Start-Process $app -PassThru
Start-Sleep 12
$window.Refresh()
Assert (-not $window.HasExited) 'the window stays open'
Assert ($window.MainWindowTitle -eq $Title) "the window has its title, not '$($window.MainWindowTitle)'"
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
