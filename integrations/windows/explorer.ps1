param(
    [ValidateSet('Install','Remove','Check')][string]$Action='Check',
    [string]$Picker=(Join-Path $env:LOCALAPPDATA 'Programs\Heddly\HeddlyPicker.exe'),
    [guid]$TestId=[guid]::Empty
)
$ErrorActionPreference = 'Stop'
$Picker = [IO.Path]::GetFullPath($Picker)
$relative = 'Software\Classes\*\shell\Heddly.Tag'
if ($TestId -ne [guid]::Empty) { $relative = "Software\HeddlyTest-$TestId" }
$root = [Microsoft.Win32.Registry]::CurrentUser
$values = @{'MUIVerb'='Tag in Heddly';'Icon'=('"'+$Picker+'",0');'MultiSelectModel'='Single'}
$command = '"' + $Picker + '" --file "%1"'
$key = $root.OpenSubKey($relative)
if ($null -ne $key) {
    try {
        $child = $key.OpenSubKey('command')
        if (!$child) { throw 'Unrecognized Explorer entry. Left untouched.' }
        try {
            if ($key.SubKeyCount -ne 1 -or $child.SubKeyCount -ne 0 -or
                $key.ValueCount -ne $values.Count -or $child.ValueCount -ne 1 -or
                $child.GetValue('') -cne $command) { throw 'Explorer command changed. Left untouched.' }
            foreach ($name in $values.Keys) {
                if ($key.GetValue($name) -cne $values[$name]) { throw 'Explorer entry changed. Left untouched.' }
            }
        } finally { $child.Dispose() }
    } finally { $key.Dispose() }
    if ($Action -eq 'Remove') {
        $root.DeleteSubKey("$relative\command")
        $root.DeleteSubKey($relative)
    } else { return $command }
} elseif ($Action -eq 'Install') {
    if (![IO.File]::Exists($Picker)) { throw 'Install the picker first.' }
    $key = $root.CreateSubKey($relative)
    try {
        if ($key.SubKeyCount -or $key.ValueCount) { throw 'Explorer entry already exists.' }
        foreach ($name in $values.Keys) { $key.SetValue($name,$values[$name]) }
        $child = $key.CreateSubKey('command')
        try { $child.SetValue('', $command) } finally { $child.Dispose() }
    } finally { $key.Dispose() }
} elseif ($Action -eq 'Check') { throw 'Explorer action is not registered.' }
