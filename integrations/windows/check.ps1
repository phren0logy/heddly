$ErrorActionPreference = 'Stop'
$dir = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
$old = $env:HEDDLY_DB
$id = [guid]::NewGuid()
$reg = Join-Path $PSScriptRoot 'explorer.ps1'
$bin = Join-Path $dir 'Heddly tools'
New-Item -ItemType Directory -Path $bin | Out-Null
$panel = Join-Path $bin 'HeddlyPicker.exe'
$cli = Join-Path $bin 'heddly.exe'
try {
    Copy-Item target\release\PanelTest.exe $panel
    Copy-Item target\release\heddly.exe $cli
    $env:HEDDLY_DB = Join-Path $dir 'library.db'
    & $cli init
    if ($LASTEXITCODE) { throw 'init failed' }
    $file = Join-Path $dir ('Caf'+[char]233+' & budget 100%.txt')
    Set-Content -LiteralPath $file -Value 'synthetic'
    & $reg Install $panel $id
    $cmd = & $reg Check $panel $id
    if ($cmd -cne ('"'+$panel+'" --file "%1"')) { throw 'Unexpected Explorer command' }
    # Use Explorer's actual quoted argument template, with no command shell.
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = $panel
    $start.UseShellExecute = $false
    $start.Arguments = $cmd.Substring($panel.Length + 3).Replace('%1', $file)
    $process = [Diagnostics.Process]::Start($start)
    try {
        if (!$process.WaitForExit(20000)) { $process.Kill(); throw 'Explorer edit timed out' }
        if ($process.ExitCode) { throw 'Explorer edit failed' }
    } finally { $process.Dispose() }
    Add-Type -AssemblyName System.Drawing
    $icon = [Drawing.Icon]::ExtractAssociatedIcon((Resolve-Path 'target\release\HeddlyPicker.exe').Path)
    if (!$icon) { throw 'Missing picker icon' }
    $icon.Dispose()
    & $panel
    if ($LASTEXITCODE) { throw 'Browse and cancel failed' }
    # Notes folder (OKF) on a synthetic fixture. Its selection, cache and
    # Syncthing home are all private to this test.
    $notes = Join-Path $dir 'Personal'
    New-Item -ItemType Directory -Path (Join-Path $notes 'Proposals') | Out-Null
    $utf8 = New-Object Text.UTF8Encoding($false)
    $fixture = @{
        'index.md' = "---`nokf_version: `"0.3`"`n---`n"
        'orchard.md' = "---`nstandard: PortableAI`ndocument_type: software-project`nspec_version: `"0.3`"`ndocument_name: Orchard`ntype: Project`ntitle: Orchard`ntags: [sync, orchard]`n---`nSync requires explicit Send after reconnect.`n"
        'old.md' = "---`ntype: Project`ntitle: Orchard (old)`nstatus: deprecated`nsuperseded_by: orchard.md`ntags: [sync]`n---`nSync was automatic.`n"
        'trial.md' = "---`ntype: Note`ntitle: Trial`nstatus: draft`nstale_after: 2026-12-18T00:00:00Z`ntags: [trial]`n---`nTrying.`n"
        'kit.md' = "---`nstandard: PortableAI`ndocument_type: persona`nspec_version: `"0.3`"`ndocument_name: Kit`ntype: Persona`ntitle: Kit`ntags: [persona]`n---`n## Private`n`nReminder: take the umbrella on Thursday.`n"
    }
    foreach ($name in $fixture.Keys) { [IO.File]::WriteAllText((Join-Path $notes $name), $fixture[$name], $utf8) }
    $saved = @{}
    foreach ($name in 'HEDDLY_OKF_CONFIG','LOCALAPPDATA','STHOMEDIR','PANEL_NOTES') {
        $saved[$name] = [Environment]::GetEnvironmentVariable($name)
    }
    try {
        $env:HEDDLY_OKF_CONFIG = Join-Path $dir 'okf.json'
        $env:LOCALAPPDATA = Join-Path $dir 'local'
        $env:STHOMEDIR = Join-Path $dir 'syncthing'
        $env:PANEL_NOTES = $notes
        & $panel --notes
        if ($LASTEXITCODE) { throw 'Notes folder failed' }
    } finally {
        foreach ($name in $saved.Keys) { [Environment]::SetEnvironmentVariable($name, $saved[$name]) }
    }
    $row = & $cli find home/kitchen | ConvertFrom-Json
    if ($row.status -ne 'present') { throw 'Escape changed assignments' }
    & $cli summon app demo:test
    if ($LASTEXITCODE) { throw 'Dispatch failed' }
    for ($i=0; $i -lt 60; $i++) {
        $rows = @(& $cli find home/kitchen | ForEach-Object { $_ | ConvertFrom-Json })
        if ($rows.target -contains 'demo:test') { break }
        Start-Sleep -Milliseconds 150
    }
    if ($rows.Count -ne 2 -or $rows.target -notcontains 'demo:test') { throw 'Incorrect saved tags' }
    # Never remove a registration that has been customized by the user.
    $testKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\HeddlyTest-$id",$true)
    try {
        $testKey.SetValue('MUIVerb','Custom label')
        $refused = $false
        try { & $reg Remove $panel $id } catch { $refused = $true }
        if (!$refused -or $testKey.GetValue('MUIVerb') -ne 'Custom label') { throw 'Custom action overwritten' }
        $testKey.SetValue('MUIVerb','Tag in Heddly')
    } finally { $testKey.Dispose() }
    & $reg Remove $panel $id
    if ([Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\HeddlyTest-$id")) { throw 'Removal failed' }
    Write-Output 'PASS Windows hotkey notification, unsaved edit, Escape, Explorer command, icon, notes folder, app dispatch and removal'
} finally {
    $env:HEDDLY_DB = $old
    & $reg Remove $panel $id
    Remove-Item -LiteralPath $dir -Recurse -Force
}
