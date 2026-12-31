# Installs the last RustMouse, as this was called up to 0.2.2, and updates it to
# this version as its updater does. It changes the computer it runs on: only
# for CI's.
param([Parameter(Mandatory)] [string] $Old, [Parameter(Mandatory)] [string] $Setup)
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'Only on a computer of the CI.' }

$log = "$env:RUNNER_TEMP\upgrade.log"
function Assert($what, $ok) {
    if (-not $ok) { throw "not so: $what" }
    Write-Host "ok: $what"
}
function Invoke-Setup($program, $options) {
    $process = Start-Process $program $options -PassThru
    if (-not $process.WaitForExit(240000)) { $process.Kill(); throw "$program $options does not end" }
    if ($process.ExitCode) {
        Get-Content $log -ErrorAction SilentlyContinue
        throw "$program ${options}: $($process.ExitCode)"
    }
}

$folder = "$env:ProgramFiles\RustMouse"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$approved = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
$menu = [Environment]::GetFolderPath('CommonPrograms')
$addin = '{1B514D2C-5C78-4873-A30B-3D05EB48E1E3}'
$list = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\RustMouse'
$command = "`"$folder\3DxService.exe`" --stay"

Invoke-Setup $Old "--silent --no-start --desktop --log=$log"
Assert 'RustMouse is there' (Test-Path "$folder\rustmouse-settings.exe")
$settings = '{"manual_start": false}'
New-Item "$env:APPDATA\RustMouse", "$env:LOCALAPPDATA\RustMouse\web" -ItemType Directory -Force | Out-Null
Set-Content "$env:APPDATA\RustMouse\settings.json" $settings
Set-Content "$env:LOCALAPPDATA\RustMouse\web\mine.txt" 'mine'
$server = Start-Process "$folder\3DxService.exe" '--stay' -PassThru -WindowStyle Hidden
Start-Sleep 3
Assert 'its server runs' (-not $server.HasExited)
Assert 'it starts with Windows' ((Get-ItemProperty $run).RustMouse -eq $command)
# The user has switched that off in Windows' settings.
if (-not (Test-Path $approved)) { New-Item $approved -Force | Out-Null }
Set-ItemProperty $approved RustMouse ([byte[]](3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)) -Type Binary

Invoke-Setup $Setup "--silent --everyone --no-start --log=$log"
Assert 'the old server has ended' $server.HasExited
Assert 'the new program is in the same folder' (Test-Path "$folder\tidy3dmouse-settings.exe")
Assert 'and in no other' (-not (Test-Path "$env:ProgramFiles\Tidy3DMouse"))
foreach ($gone in 'rustmouse-settings.exe', 'x64\RustMouseSW.dll') {
    Assert "$gone is gone" (-not (Test-Path "$folder\$gone"))
}
Assert 'Windows lists the new name' ((Get-ItemProperty $list).DisplayName -eq 'Tidy3DMouse')
foreach ($place in $menu, [Environment]::GetFolderPath('CommonDesktopDirectory')) {
    Assert "$place has the new name only" `
        ((Test-Path "$place\Tidy3DMouse.lnk") -and -not (Test-Path "$place\RustMouse.lnk"))
}
Assert 'SolidWorks has the new name' ((Get-ItemProperty "HKLM:\SOFTWARE\SolidWorks\AddIns\$addin").Title -eq 'Tidy3DMouse')
$dll = (Get-Item "HKLM:\SOFTWARE\Classes\CLSID\$addin\InprocServer32").GetValue('')
Assert 'and starts the new add-in' ($dll -eq "$folder\x64\Tidy3DMouseSW.dll" -and (Test-Path $dll))
foreach ($view in 'SOFTWARE', 'SOFTWARE\WOW6432Node') {
    Assert "applications find it in $view" ((Get-ItemProperty "HKLM:\$view\3Dconnexion\3DxWare").'Home Directory' -eq "$folder\")
}

$server = Start-Process "$folder\3DxService.exe" '--stay' -PassThru -WindowStyle Hidden
Start-Sleep 3
Assert 'the new server runs' (-not $server.HasExited)
Assert 'the settings came along' ((Get-Content "$env:APPDATA\Tidy3DMouse\settings.json") -eq $settings)
Assert 'and the other files' (Test-Path "$env:LOCALAPPDATA\Tidy3DMouse\web\mine.txt")
foreach ($base in $env:APPDATA, $env:LOCALAPPDATA) {
    Assert "$base has no old folder" (-not (Test-Path "$base\RustMouse"))
}
$entries = Get-ItemProperty $run
Assert 'the start with Windows has the new name only' ($entries.Tidy3DMouse -eq $command -and -not $entries.RustMouse)
$state = Get-ItemProperty $approved
Assert 'and is still switched off' ($state.Tidy3DMouse[0] -eq 3 -and -not $state.RustMouse)

Invoke-Setup "$folder\uninstall.exe" '--silent'
foreach ($base in $env:APPDATA, $env:LOCALAPPDATA) {
    Assert "$base has nothing left" (-not (Test-Path "$base\Tidy3DMouse"))
}
Assert 'nor has the start with Windows' (-not (Get-ItemProperty $run -ErrorAction SilentlyContinue).Tidy3DMouse)
foreach ($i in 1..80) { if (-not (Test-Path $folder)) { break }; Start-Sleep -Milliseconds 250 }
Assert 'the folder is gone' (-not (Test-Path $folder))
