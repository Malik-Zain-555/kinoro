# Installs the package of the Store and tries it: try.ps1 -Package x.msix -Video try.mp4 -Shots folder
# Only for computers that are thrown away afterwards, because they have to trust a certificate made here.
param(
    [Parameter(Mandatory)] [string] $Package,
    [Parameter(Mandatory)] [string] $Video,
    [Parameter(Mandatory)] [string] $Shots
)
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'not on your own computer' }
$id = Get-Content -Raw "$PSScriptRoot\identity.json" | ConvertFrom-Json
$tools = (Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\signtool.exe" | Select-Object -Last 1).FullName
$signed = Join-Path $env:RUNNER_TEMP 'signed.msix'
Copy-Item $Package $signed
$cert = New-SelfSignedCertificate -Type Custom -Subject $id.publisher -KeyUsage DigitalSignature -CertStoreLocation Cert:\CurrentUser\My `
    -TextExtension '2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}'
Export-Certificate -Cert $cert -FilePath "$env:RUNNER_TEMP\test.cer" | Out-Null
Import-Certificate "$env:RUNNER_TEMP\test.cer" -CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null
& $tools sign /fd SHA256 /sha1 $cert.Thumbprint $signed
if ($LASTEXITCODE -ne 0) { throw 'not signed' }

Add-AppxPackage $signed
$app = Get-AppxPackage $id.name
if (-not $app) { throw 'not installed' }
"installed: $($app.PackageFullName)"
foreach ($f in 'SwoopPlayer.exe', 'SwoopSpeech.exe', 'ffmpeg.exe', 'licenses\ffmpeg.txt') {
    if (-not (Test-Path (Join-Path $app.InstallLocation $f))) { throw "$f is missing" }
}

$alias = "$env:LOCALAPPDATA\Microsoft\WindowsApps\SwoopPlayer.exe"
if (-not (Test-Path $alias)) { throw 'it cannot be started by its name' }
$shot = $Shots -replace '\\', '/'
$env:SWOOP_PLAYER_NOTES = '1'
$env:SWOOP_PLAYER_SETTINGS = "$env:RUNNER_TEMP\store.json"
'{"volume":0,"folders":[],"size":[1100,700]}' | Set-Content -Encoding ascii $env:SWOOP_PLAYER_SETTINGS
$env:SWOOP_PLAYER_TRY = "wait 8; print; shot $shot/store-video.png; key Escape; wait 1; quit"
$p = Start-Process $alias "`"$Video`"" -PassThru -RedirectStandardOutput said.txt -RedirectStandardError notes.txt
if (-not $p.WaitForExit(60000)) { $p.Kill(); throw 'it does not end' }
Get-Content said.txt, notes.txt
if (-not (Select-String -Quiet 'at [1-9]' said.txt)) { throw 'it does not play' }
if (-not (Select-String -Quiet 'from the Store: true' notes.txt)) { throw 'it does not know that it is from the Store' }
$env:SWOOP_PLAYER_TRY = "wait 3; shot $shot/store-home.png; wait 1; quit"
Start-Process $alias -Wait
Remove-Item Env:SWOOP_PLAYER_*

# The check Microsoft does too. It needs a screen that not every computer has, so it only tells.
$kit = "${env:ProgramFiles(x86)}\Windows Kits\10\App Certification Kit\appcert.exe"
if (Test-Path $kit) {
    & $kit reset | Out-Null
    & $kit test -appxpackagepath $signed -reportoutputpath "$Shots\store-check.xml" | Select-Object -Last 5
}
Get-AppxPackage $id.name | Remove-AppxPackage
if (Get-AppxPackage $id.name) { throw 'not removed' }
'removed'
