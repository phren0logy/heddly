# Run the native WPF and Explorer checks in a child process so no environment changes leak.
$ErrorActionPreference = 'Stop'
$build = Join-Path $PSScriptRoot 'integrations\windows\build.ps1'
& powershell.exe -NoProfile -NonInteractive -File $build -Test
if ($LASTEXITCODE) { throw "Desktop checks failed ($LASTEXITCODE)" }
