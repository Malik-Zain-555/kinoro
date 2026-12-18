# Makes the package for the Microsoft Store out of the programs that were built: package.ps1 -Ffmpeg ffmpeg.exe -Out x.msix
# It is not signed. Microsoft signs it after the check, and for a test any certificate will do.
param(
    [Parameter(Mandatory)] [string] $Ffmpeg,
    [Parameter(Mandatory)] [string] $Out,
    [string] $Built = 'target\release'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path (Split-Path $PSScriptRoot)
Set-Location $root
# What Microsoft gave the app. Not secret, it is in every installed copy.
$id = Get-Content -Raw "$PSScriptRoot\identity.json" | ConvertFrom-Json
$version = [regex]::Match((Get-Content -Raw Cargo.toml), '(?m)^version = "([\d.]+)"').Groups[1].Value
$sdk = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" | Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
if (-not $sdk) { throw 'the Windows SDK is missing' }
$tools = $sdk.DirectoryName

function Invoke-Tool([string] $program, [string[]] $with) {
    $said = & $program @with
    if ($LASTEXITCODE -ne 0) { throw "$program failed:`n$($said -join "`n")" }
}

$dir = Join-Path ([IO.Path]::GetTempPath()) ('kinoro-store-' + [Guid]::NewGuid())
New-Item -ItemType Directory "$dir\Assets", "$dir\licenses" | Out-Null
try {
    Copy-Item "$Built\Kinoro.exe", "$Built\KinoroSpeech.exe" $dir
    Copy-Item $Ffmpeg "$dir\ffmpeg.exe"
    Copy-Item "$PSScriptRoot\licenses\*", 'LICENSE-MIT', 'LICENSE-APACHE' "$dir\licenses"

    # The picture in all sizes Windows asks for. "unplated" is the one on the taskbar.
    $sizes = @{ 'StoreLogo.png' = 50; 'StoreLogo.scale-200.png' = 100; 'Square150x150Logo.png' = 150; 'Square150x150Logo.scale-200.png' = 300; 'Square44x44Logo.png' = 44; 'Square44x44Logo.scale-200.png' = 88 }
    foreach ($n in 16, 24, 32, 48, 256) {
        $sizes["Square44x44Logo.targetsize-$n.png"] = $n
        $sizes["Square44x44Logo.targetsize-${n}_altform-unplated.png"] = $n
        $sizes["Square44x44Logo.targetsize-${n}_altform-lightunplated.png"] = $n
    }
    foreach ($s in $sizes.GetEnumerator()) {
        Invoke-Tool $Ffmpeg @('-v', 'error', '-y', '-i', 'packaging\icon.png', '-vf', "scale=$($s.Value):$($s.Value):flags=lanczos,format=rgba", '-frames:v', '1', "$dir\Assets\$($s.Key)")
    }

    # The same kinds of files the player itself knows.
    $source = Get-Content -Raw src\play\player.rs
    $kinds = {
        param($name)
        $list = [regex]::Match($source, "(?s)const ${name}: \[&str; \d+\]\s*=\s*\[(.*?)\]").Groups[1].Value
        $all = [regex]::Matches($list, '"(\w+)"') | ForEach-Object { "              <uap:FileType>.$($_.Groups[1].Value)</uap:FileType>" }
        if (-not $all) { throw "no $name" }
        $all -join "`n"
    }
    $m = Get-Content -Raw "$PSScriptRoot\AppxManifest.xml"
    $fill = @{
        NAME = $id.name; PUBLISHER = $id.publisher; PUBLISHER_NAME = $id.publisherName; DISPLAY = $id.displayName
        VERSION = $version; VIDEOS = & $kinds 'VIDEOS'; SONGS = & $kinds 'SONGS'
    }
    foreach ($f in $fill.GetEnumerator()) { $m = $m.Replace("@$($f.Key)@", $f.Value) }
    if ($m -match '@[A-Z_]+@') { throw "nothing for $($Matches[0])" }
    [IO.File]::WriteAllText("$dir\AppxManifest.xml", $m)

    $config = "$dir.xml"
    Invoke-Tool "$tools\makepri.exe" @('createconfig', '/cf', $config, '/dq', 'en-US', '/pv', '10.0.0', '/o')
    Invoke-Tool "$tools\makepri.exe" @('new', '/pr', $dir, '/cf', $config, '/of', "$dir\resources.pri", '/o')
    Remove-Item $config
    Invoke-Tool "$tools\makeappx.exe" @('pack', '/d', $dir, '/p', $Out, '/o')
    '{0}: {1:n0} MB, version {2}' -f $Out, ((Get-Item $Out).Length / 1MB), $version
} finally {
    Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
}
