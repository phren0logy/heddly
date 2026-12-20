param([switch]$Test, [switch]$Probe)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..\..')
try {
    cargo build --locked --release --target-dir target
    if ($LASTEXITCODE) { throw 'Rust build failed' }
    $fx = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319'
    $csc = Join-Path $fx 'csc.exe'
    $flags = @('/nologo','/optimize+','/platform:x64','/codepage:65001',
        "/lib:$fx","/lib:$fx\WPF",'/reference:PresentationCore.dll,PresentationFramework.dll,WindowsBase.dll,System.Xaml.dll,System.Web.Extensions.dll,System.Windows.Forms.dll,System.Drawing.dll',
        '/win32icon:integrations\windows\heddly.ico',
        '/resource:integrations\windows\Picker.xaml,Picker.xaml',
        'integrations\windows\Desktop.cs','integrations\windows\Picker.cs','integrations\windows\Notes.cs','integrations\windows\Worker.cs')
    & $csc /target:winexe /out:target\release\HeddlyPicker.exe @flags
    if ($LASTEXITCODE) { throw 'Picker build failed' }
    if ($Test -or $Probe) {
        & $csc /target:exe /define:PANEL_TEST /out:target\release\PanelTest.exe @flags integrations\windows\Check.cs
        if ($LASTEXITCODE) { throw 'Test build failed' }
        if ($Test) { & "$PSScriptRoot\check.ps1" }
    }
} finally { Pop-Location }
