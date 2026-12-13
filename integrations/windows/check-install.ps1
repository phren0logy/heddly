# Check the staged production executable using a disposable Explorer key.
param([Parameter(Mandatory=$true)][string]$Picker)
$ErrorActionPreference = 'Stop'
$reg = Join-Path $PSScriptRoot 'explorer.ps1'
$id = [guid]::NewGuid()
Add-Type -AssemblyName System.Drawing
$icon = [Drawing.Icon]::ExtractAssociatedIcon($Picker)
if (!$icon) { throw 'Missing picker icon' }
$icon.Dispose()
try {
    & $reg Install $Picker $id
    if ((& $reg Check $Picker $id) -cne ('"'+$Picker+'" --file "%1"')) {
        throw 'Incorrect file action'
    }
} finally {
    & $reg Remove $Picker $id
}
if ([Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\HeddlyTest-$id")) {
    throw 'Test key left behind'
}
