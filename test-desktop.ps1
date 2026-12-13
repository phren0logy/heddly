param([switch]$Live, [switch]$CheckLive)
# Run the native WPF and Explorer checks in a child process so no environment changes leak.
$ErrorActionPreference = 'Stop'
if ($args.Count) { throw 'Usage: .\test-desktop.ps1 [-Live | -CheckLive]' }
if ($Live -or $CheckLive) {
    if ($Live -and $CheckLive) { throw 'Choose -Live or -CheckLive' }
    $mode = if ($Live) { '--live' } else { '--check-live' }
    Push-Location $PSScriptRoot
    try {
        if (Get-Command py.exe -ErrorAction SilentlyContinue) {
            & py.exe -3 integrations\desktop\live.py $mode
        } elseif (Get-Command python.exe -ErrorAction SilentlyContinue) {
            & python.exe integrations\desktop\live.py $mode
        } else {
            Write-Output 'BLOCKED Windows requires Python 3 for the isolation tests'
            exit 2
        }
        exit $LASTEXITCODE
    } finally { Pop-Location }
}
$build = Join-Path $PSScriptRoot 'integrations\windows\build.ps1'
& powershell.exe -NoProfile -NonInteractive -File $build -Test
if ($LASTEXITCODE) { throw "Desktop checks failed ($LASTEXITCODE)" }
