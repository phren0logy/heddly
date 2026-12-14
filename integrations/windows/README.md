# Heddly for Windows

Open **Heddly** from Start or run `HeddlyPicker.exe`. The app stays in the notification area until you choose **Quit Heddly**. Use **Ctrl+Alt+Y** to bring it back. If another app owns that shortcut, click the tray icon. Heddly does not start at sign-in.

Type to search. Press **Ctrl+J** to find an existing tag related by meaning, if the [local model](../../docs/semantic-suggestions.md) is on. Use **Tab** to filter by a suggested tag and **Backspace** in an empty field to remove a filter. Use the arrows to select a result. **Enter** opens it and **Ctrl+Enter** edits its tags. In the editor, **Enter** toggles a tag. Clear any remaining search text and press **Ctrl+Enter** to save. **Esc** discards unsaved changes.

For one local file, right-click in Explorer and choose **Tag in Heddly**. On Windows 11 it may be under **Show more options**. This panel closes after editing and does not start the tray app or sync.

## Try a private library

These commands create a new temporary directory and leave your normal library alone. They do not start sync.

```powershell
$cli = Join-Path $env:LOCALAPPDATA 'Programs\Heddly\heddly.exe'
$trial = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
New-Item -ItemType Directory -Path $trial | Out-Null
$db = Join-Path $trial 'test.db'
$file = Join-Path $trial 'Kitchen quote.txt'
Set-Content -LiteralPath $file -Value 'Sample quote'
& $cli --db $db init
& $cli --db $db tag file $file home/kitchen quotes
& $cli --db $db tag url 'https://example.org/cabinets' home/kitchen
& $cli --db $db find home
& $cli --db $db summon browse
```

The search should return a file and a web page. Use **Esc** to leave the picker. Run `& $cli --db $db menu` to edit tags or copy a path. The temporary library and sample file stay in `$trial` until you remove that directory.

## Use a regular library

The desktop app creates the standard library on first use. For command-line setup run `& $cli init` once. Without overrides the database is `%LOCALAPPDATA%\Heddly\library.db`. An absolute `XDG_DATA_HOME` changes the data root. Use `--db` or `HEDDLY_DB` for a separate database.

**Sync is enabled by default.** The tray app runs sync for the standard library. To keep tags local, run `& $cli sync off` after initialization and before starting the tray app. For command-line use without the tray, start `& $cli sync run` in a separate terminal to exchange tags with eligible devices under your Tailscale account. Stop that process with **Ctrl+C**. No firewall or Tailscale settings are changed.

[Sync](../../docs/sync.md) shares tag history, file path hints, URLs and app references. Original documents stay on their devices. Windows drive paths travel as slash-rooted hints such as `/C:/Projects/quote.txt`. A foreign file can remain unbound indefinitely. Use `link` to identify a local copy and `repair` to review a moved or replaced file.

Use local drive paths for this pilot. File checks use the volume serial number, file ID and creation time. Network shares, device paths and paths that require an extended-length prefix are outside the pilot.

## Build from source

Use Rust with the x64 MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. From the repository root run the following.

```powershell
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
.\integrations\windows\build.ps1 -Test
```

The build uses the Windows .NET Framework compiler and WPF desktop controls. Tests use a temporary library and an isolated registry key. For a fresh per-user installation, copy `target\release\heddly.exe`, `target\release\HeddlyPicker.exe` and `integrations\windows\explorer.ps1` into `%LOCALAPPDATA%\Programs\Heddly`. Create a Start shortcut to the picker if desired. Quit the tray app and back up that folder before upgrading.

Run these commands in the installed folder to add or verify the optional Explorer action.

```powershell
.\explorer.ps1 Install
.\explorer.ps1 Check
```

Run `.\explorer.ps1 Remove` before moving or deleting the program. The script refuses to overwrite a customized entry. Removing the program leaves the library intact. Document recommendations are unavailable in this pilot.
