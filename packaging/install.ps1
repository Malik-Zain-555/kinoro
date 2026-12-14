# Installs or updates Swoop Player on Windows, for the current user and without administrator rights.
#   irm https://github.com/Malik-Zain-555/swoop-player/releases/latest/download/install.ps1 | iex
# Remove it again in Settings, Apps, Installed apps.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # the progress bar makes downloads many times slower
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    $from = if ($env:SWOOP_FROM) { $env:SWOOP_FROM } else { 'https://github.com/Malik-Zain-555/swoop-player/releases/latest/download' }
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('swoop-player-' + [Guid]::NewGuid())
    New-Item -ItemType Directory $tmp | Out-Null
    try {
        Write-Host 'Downloading Swoop Player'
        $exe = Join-Path $tmp 'SwoopPlayer.exe'
        $sums = Join-Path $tmp 'SHA256SUMS.txt'
        Invoke-WebRequest "$from/SwoopPlayer.exe" -OutFile $exe -UseBasicParsing
        Invoke-WebRequest "$from/SHA256SUMS.txt" -OutFile $sums -UseBasicParsing
        $want = Get-Content $sums | Where-Object { $_ -match '^([0-9a-f]{64}) [ *]SwoopPlayer\.exe$' } | ForEach-Object { $Matches[1] }
        if (-not $want -or (Get-FileHash $exe -Algorithm SHA256).Hash -ne $want) { throw 'The download is damaged, please try again.' }
        $how = @('--install')
        $model = Join-Path $env:LOCALAPPDATA 'Swoop\speech\parakeet-v2.gguf'
        if (-not $env:SWOOP_QUIET -and -not (Test-Path $model)) {
            Write-Host ''
            Write-Host 'Swoop Player can write English subtitles for videos that have none.'
            Write-Host 'That needs a download of 730 MB, once. After that it works without the internet.'
            # Without an answer the player asks.
            try { $said = Read-Host 'Do you want that too? (y/n)' } catch { $said = '' }
            if ($said -match '^\s*y') { $how += '--subtitles', 'yes' }
            elseif ($said -match '^\s*n') { $how += '--subtitles', 'no' }
        }
        Write-Host 'Installing'
        $p = Start-Process $exe $how -Wait -PassThru
        if ($p.ExitCode -ne 0) { throw 'Swoop Player could not be installed.' }
        $app = Join-Path $env:LOCALAPPDATA 'Programs\Swoop Player\SwoopPlayer.exe'
        if (-not $env:SWOOP_QUIET) { Start-Process $app }
        Write-Host 'Swoop Player is installed. It is in your Start menu.'
        if ($how -contains 'yes') { Write-Host 'It gets the part for the subtitles now, and shows how far it is.' }
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }
}
