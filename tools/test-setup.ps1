# Installs Tidy3DMouse on a computer with something like 3DxWare on it, checks
# both, and removes Tidy3DMouse again. It changes the computer it runs on: only
# for CI's.
param([Parameter(Mandatory)] [string] $Setup)
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'Only on a computer of the CI.' }

$log = "$env:RUNNER_TEMP\setup.log"
function Assert($what, $ok) {
    if (-not $ok) { throw "not so: $what" }
    Write-Host "ok: $what"
}
function Invoke-Setup($program, $options, $code = 0) {
    $process = Start-Process $program $options -PassThru
    if (-not $process.WaitForExit(240000)) { $process.Kill(); throw "$program $options does not end" }
    if ($process.ExitCode -ne $code) {
        Get-ChildItem $log, $env:TEMP\tidy3dmouse-remove-3dxware.log -ErrorAction SilentlyContinue | Get-Content
        throw "$program ${options}: $($process.ExitCode), not $code"
    }
}

$list = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall'
$run = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run'
$theirs = "$env:ProgramFiles\3Dconnexion"
$system = "$env:windir\System32\siappdll.dll"
$class = 'HKLM:\SOFTWARE\Classes\CLSID\{0A7E5B0D-3D3D-4C4C-9A9A-111111111111}'
$otherClass = 'HKLM:\SOFTWARE\Classes\CLSID\{0A7E5B0D-3D3D-4C4C-9A9A-222222222222}'

# What stands for 3DxWare. Its uninstaller only takes out its entry.
$key = 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Fake3DxWare'
New-Item "$list\Fake3DxWare" | Out-Null
Set-ItemProperty "$list\Fake3DxWare" DisplayName '3Dconnexion 3DxWare 10'
Set-ItemProperty "$list\Fake3DxWare" Publisher '3Dconnexion'
Set-ItemProperty "$list\Fake3DxWare" QuietUninstallString "`"$env:windir\System32\cmd.exe`" /c reg delete $key /f & rem"
New-Item "$theirs\3DxWare\deep" -ItemType Directory | Out-Null
Copy-Item "$env:windir\System32\ping.exe" "$theirs\3DxWare\3DxService.exe"
$server = Start-Process "$theirs\3DxWare\3DxService.exe" '-n 600 127.0.0.1' -PassThru -WindowStyle Hidden
New-Service Fake3DxService -BinaryPathName "`"$theirs\3DxWare\3DxService.exe`"" -StartupType Manual | Out-Null
Set-ItemProperty $run '3DxWare Service' "`"$theirs\3DxWare\3DxService.exe`" -quiet"
Set-ItemProperty $run Other 'C:\3Dconnexion\other.exe'
New-Item "$class\InprocServer32" -Force -Value "$theirs\3DxWare\TDxInput.dll" | Out-Null
New-Item "$otherClass\InprocServer32" -Force -Value 'C:\other.dll' | Out-Null
New-Item 'HKLM:\SOFTWARE\3Dconnexion\3DxViewer10' -Force | Out-Null
Set-Content $system 'made by 3Dconnexion'
$subject = 'C=MO, O=3Dconnexion SAM, CN=3Dconnexion CA (auto-generated)'
$made = New-SelfSignedCertificate -Subject $subject -CertStoreLocation Cert:\LocalMachine\My
Export-Certificate -Cert $made -FilePath "$env:RUNNER_TEMP\ca.cer" | Out-Null
Import-Certificate -FilePath "$env:RUNNER_TEMP\ca.cer" -CertStoreLocation Cert:\LocalMachine\Root | Out-Null
$settings = "$env:APPDATA\3Dconnexion\3DxWare\Cfg"
New-Item $settings -ItemType Directory | Out-Null
Set-Content "$settings\mine.xml" 'mine'

Invoke-Setup $Setup "--silent --no-start --log=$log" 1
Assert 'not without asking' ((Test-Path $theirs) -and (Test-Path "$list\Fake3DxWare"))

Invoke-Setup $Setup "--silent --no-start --replace --log=$log"
Get-Content $log, $env:TEMP\tidy3dmouse-remove-3dxware.log
Assert 'their entry is gone' (-not (Test-Path "$list\Fake3DxWare"))
Assert 'their program has ended' $server.HasExited
Assert 'their folder is gone' (-not (Test-Path $theirs))
Assert 'their service is gone' (-not (Get-Service Fake3DxService -ErrorAction SilentlyContinue))
$names = (Get-Item $run).Property
Assert 'their start entry is gone, and no other' ($names -notcontains '3DxWare Service' -and $names -contains 'Other')
Assert 'their class is gone, and no other' (-not (Test-Path $class) -and (Test-Path $otherClass))
Assert 'their registry key is gone' (-not (Test-Path 'HKLM:\SOFTWARE\3Dconnexion\3DxViewer10'))
Assert 'nobody trusts their authority' (-not (Test-Path "Cert:\LocalMachine\Root\$($made.Thumbprint)"))
Assert 'the settings of the user stay' (Test-Path "$settings\mine.xml")

$folder = "$env:ProgramFiles\Tidy3DMouse"
Assert 'the licences of the libraries are there' ((Get-Item "$folder\licenses.txt").Length -gt 100000)
foreach ($bits in 'System32', 'SysWOW64') {
    foreach ($dll in 'siappdll', 'spwini', 'TDxNavLib') {
        $source = if ($bits -eq 'System32') { 'x64' } else { 'x86' }
        $same = (Get-FileHash "$env:windir\$bits\$dll.dll").Hash -eq (Get-FileHash "$folder\$source\$dll.dll").Hash
        Assert "$bits has our $dll" $same
    }
}
foreach ($view in 'SOFTWARE', 'SOFTWARE\WOW6432Node') {
    Assert "applications find it in $view" ((Get-ItemProperty "HKLM:\$view\3Dconnexion\3DxWare").'Home Directory' -eq "$folder\")
    Assert 'with the version KiCad wants' ((Get-ItemProperty "HKLM:\$view\3Dconnexion\3DxSoftware").Version -eq '10.9.14.745')
}
$found = & "$folder\remove3dx.exe" | Where-Object { $_ -notlike '*(settings)' }
Assert "nothing of ours is taken for theirs: $found" ($LASTEXITCODE -eq 0 -and -not $found)
$mine = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
function Get-Start { (Get-ItemProperty $mine -ErrorAction SilentlyContinue).Tidy3DMouse }
Assert 'the installer itself starts nothing with Windows' (-not (Get-Start))
$device = 'New-Object -ComObject TDxInput.Device | Out-Null; if (-not $?) { exit 1 }'
$inUse = 'HKLM:\SOFTWARE\Classes\TDxInput.Device'
Assert 'TDxInput is registered' (Test-Path $inUse)
foreach ($bits in 'System32', 'SysWOW64') {
    & "$env:windir\$bits\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -Command $device
    Assert "a program in $bits can use TDxInput" ($LASTEXITCODE -eq 0)
}
$addin = '{1B514D2C-5C78-4873-A30B-3D05EB48E1E3}'
$addins = "HKLM:\SOFTWARE\SolidWorks\AddIns\$addin"
$startup = "HKCU:\SOFTWARE\SolidWorks\AddInsStartup\$addin"
Assert 'SolidWorks finds our add-in' ((Get-ItemProperty $addins).Title -eq 'Tidy3DMouse')
Assert 'and starts it' ((Get-Item $startup).GetValue('') -eq 1)
# In another program, which would keep the file from being deleted.
$make = "[Activator]::CreateInstance([Type]::GetTypeFromCLSID('$addin')) | Out-Null; if (-not `$?) { exit 1 }"
& "$env:windir\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -Command $make
Assert 'it can be made' ($LASTEXITCODE -eq 0)
# TDxInput has started the server.
Start-Process "$folder\3DxService.exe" '--quit' -WindowStyle Hidden
foreach ($i in 1..80) { if (-not (Get-Process 3DxService -ErrorAction SilentlyContinue)) { break }; Start-Sleep -Milliseconds 250 }
Assert 'the server ends when told to' (-not (Get-Process 3DxService -ErrorAction SilentlyContinue))
Remove-ItemProperty $mine Tidy3DMouse -ErrorAction SilentlyContinue

# An update while the server runs.
$ours = Start-Process "$folder\3DxService.exe" '--stay' -PassThru -WindowStyle Hidden
Start-Sleep 2
Assert 'the server runs' (-not $ours.HasExited)
Assert 'it starts with Windows' ((Get-Start) -eq "`"$folder\3DxService.exe`" --stay")
New-Item "$env:APPDATA\Tidy3DMouse" -ItemType Directory -Force | Out-Null
Set-Content "$env:APPDATA\Tidy3DMouse\settings.json" '{"manual_start": true}'
Start-Sleep 4
Assert 'the user can switch that off' (-not (Get-Start))
Set-Content "$env:APPDATA\Tidy3DMouse\settings.json" '{}'
Start-Sleep 4
Assert 'and on again' ([bool](Get-Start))
Invoke-Setup $Setup "--silent --no-start --log=$log"
Assert 'an update has ended it' $ours.HasExited

Invoke-Setup "$folder\uninstall.exe" '--silent'
foreach ($bits in 'System32', 'SysWOW64') {
    foreach ($dll in 'siappdll', 'spwini', 'TDxNavLib') {
        Assert "$bits no longer has $dll" (-not (Test-Path "$env:windir\$bits\$dll.dll"))
    }
}
Assert 'TDxInput is not registered' (-not (Test-Path $inUse))
Assert 'nothing is left for SolidWorks' (-not (Test-Path 'HKLM:\SOFTWARE\SolidWorks') -and -not (Test-Path 'HKCU:\SOFTWARE\SolidWorks'))
Assert 'the registry keys are gone' (-not (Test-Path 'HKLM:\SOFTWARE\3Dconnexion') -and -not (Test-Path 'HKLM:\SOFTWARE\WOW6432Node\3Dconnexion'))
Assert 'it no longer starts with Windows' (-not (Get-Start))
Assert 'the settings are gone' (-not (Test-Path "$env:APPDATA\Tidy3DMouse"))
foreach ($i in 1..80) { if (-not (Test-Path $folder)) { break }; Start-Sleep -Milliseconds 250 }
Assert 'the folder is gone' (-not (Test-Path $folder))

# Their settings go only if that is wanted.
& "$PSScriptRoot\..\package\remove3dx.exe" --remove --settings
Assert 'nothing of 3DxWare is left' ($LASTEXITCODE -eq 0 -and -not (Test-Path "$env:APPDATA\3Dconnexion"))
Remove-ItemProperty $run Other
