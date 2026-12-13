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
    & $panel --file $file
    if ($LASTEXITCODE) { throw 'Explorer edit failed' }
    & $panel
    if ($LASTEXITCODE) { throw 'Browse and cancel failed' }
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
    Write-Output 'PASS Windows panel, Escape, Explorer command, app dispatch and removal'
} finally {
    $env:HEDDLY_DB = $old
    & $reg Remove $panel $id
    Remove-Item -LiteralPath $dir -Recurse -Force
}
