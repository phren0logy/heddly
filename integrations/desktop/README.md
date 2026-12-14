# Desktop access

The optional [Omarchy overlay](../omarchy/README.md) opens search on Super+Y and the editor on single-file launches. The shared menu and Open With action work without Dashtext or Folio. Use the menu in a terminal with `heddly menu`. Without the plugin the launcher opens a floating terminal on Omarchy and uses `xdg-terminal-exec` elsewhere. The picker inherits the terminal palette and font.

## Install for one user

From the repository root, build the pilot, place it on your desktop session's PATH and register the desktop entries. The example preserves existing files. Check any existing installation before updating. Use a test library while the format evolves.

```sh
cargo build --release --locked
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$HOME/.local/bin" "$apps"
cp -n target/release/heddly integrations/desktop/heddly-desktop "$HOME/.local/bin/"
cp -n integrations/desktop/*.desktop "$apps/"
icons="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/256x256/apps"
mkdir -p "$icons"
cp -n assets/heddly.png "$icons/"
update-desktop-database "$apps"
```

First use only, run `heddly init`. This creates a private local library under `$XDG_DATA_HOME/heddly` or `~/.local/share/heddly`. To use a separate database, set `HEDDLY_DB` consistently for the desktop session and CLI before initialization. Initialization refuses to overwrite an existing library.

Launch **Heddly** from the app launcher. For single files, use **Open With → Edit Tags in Heddly**. The [desktop entry](heddly-tag.desktop) lists common file types. File managers decide which handlers to show. To cover another type, pass the absolute path to `heddly-desktop` as a single argument. No file association needs to become the default.

## Theme colors

The Omarchy package installs Heddly’s two-tag H for Papercraft and Arcade. Run `omarchy-theme-set-icons` after installation or removal. Omarchy redraws it automatically on theme changes. Original and other desktops use the blue and mauve PNG. For a manual Omarchy install, copy `assets/heddly.svg.tpl` into both `~/.config/omarchy/icons/papercraft/` and `~/.config/omarchy/icons/arcade/` first. Preserve any custom drawings.

To regenerate all platform icons after editing the template, run `python3 assets/build.py` with `rsvg-convert` on PATH.

## Reversible upgrades

For a managed install, use [package.py](package.py) instead of copying files manually. Keep a separate copy of each built release, including its exact `target/release/heddly` and the `integrations` and `assets` directories. Rebuilding in the old directory can destroy your rollback copy. Close the picker before changing files.

The examples include the optional Omarchy overlay. Omit `--overlay` throughout for a generic desktop. Run only the command for the operation you want.

```sh
# Fresh install
python3 integrations/desktop/package.py --overlay --next /path/to/first-build
# Upgrade
python3 integrations/desktop/package.py --overlay --previous /path/to/first-build --next /path/to/second-build
# Roll back
python3 integrations/desktop/package.py --overlay --previous /path/to/second-build --next /path/to/first-build
# Remove the first build
python3 integrations/desktop/package.py --overlay --previous /path/to/first-build
```

The tool checks file contents and permissions before writing. It refuses conflicts and symlink destinations. It replaces files individually and restores earlier files if a write fails. A power loss can interrupt the sequence. It leaves libraries, shortcuts, plugin placement, Folio and Dashtext alone. For a manual installation, use this tool only if the previous build matches all installed files exactly.

After changing files, run `update-desktop-database "${XDG_DATA_HOME:-$HOME/.local/share}/applications"`. For the overlay, run `omarchy-shell shell rescanPlugins` and enable `local.heddly` on first use. Disable it before removal. To test the package without installing it, run `python3 -B integrations/desktop/check-package.py` after building the release.

## Keyboard

On Omarchy, check `omarchy menu keybindings --print` for an unused shortcut. The [optional binding](heddly.lua) uses Super+Y. If free, add that line to `~/.config/hypr/bindings.lua`. On other desktops, assign a shortcut to `heddly-desktop` in system settings. No keyboard listener runs in the background.

The following keys apply to the terminal menu. See the [graphical shortcuts](../omarchy/README.md#interaction) for Super+Y.

| Key | Action |
| --- | --- |
| Type or paste | Filter choices or enter a new name |
| Arrows, then Space | Toggle a tag |
| Enter | Choose a result or add the typed tag |
| Tab / Shift+Tab | Move focus |
| Ctrl+S or Ctrl+Enter | Save all changes or submit a search. Some terminals only distinguish Ctrl+S. |
| Esc | Clear the filter or leave the list, then cancel |
| Ctrl+C | Cancel immediately |

**Tag a file or link** accepts one absolute path, local file URI, HTTP(S) URL or Dashtext link. Paste explicitly using the terminal's paste shortcut. The menu does not inspect active windows or read the clipboard.

**Find and open** searches for all chosen tags and opens the selected file or web address through `xdg-open`. **Edit existing tags** works on app references too. A proprietary app reference has no automatic opener. **Tag a Dashtext draft** requires Dashtext on PATH.

## Open and Save As dialogs

From any window where the desktop shortcut works, choose **Copy file path for Open** or **Copy folder path for Save As**. Select tags and a local match. Paste into the dialog's location field. These commands require `wl-copy` and replace the clipboard only after selection. Folder suggestions come from tagged files.

For a new file, paste the intended absolute path under **Tag a file or link**. The parent folder must exist. Choose tags, return to the application and save the file. Confirm the pending edit in Heddly with Ctrl+S. If the file is absent the picker preserves the choices for retry. Cancel if the destination changed. The picker never creates or watches a file. Pending choices live only in that window.

This works alongside an existing dialog. It cannot insert a tag field into every application's own dialog. Apps with a save callback can use the [writable API](../../docs/app-integration.md#save-dialogs-and-file-browsers) to apply choices on success.

## Optional Folio integration

Folio can show **Edit Tags…** on a single local file and display assignments in the details column. Install only if you want those additions. The shared launcher and `heddly` on Folio's PATH are required. From the repository root run the following for a new plugin directory.

```sh
plugin="${XDG_DATA_HOME:-$HOME/.local/share}/folio/plugins/heddly"
mkdir -p "$(dirname "$plugin")"
mkdir -m700 "$plugin" && cp -n integrations/folio/heddly/* "$plugin/"
```

Press F5 in Folio to load it or refresh cached details after editing. Folio chooses which actions it surfaces in chooser windows. The shared menu remains available independently. [Dashtext actions](../dashtext/README.md) are a separate option.

## Remove

Remove the optional shortcut line, the files you installed under `~/.local/bin`, the two desktop entries, the installed icon PNG and templates, and any optional Folio plugin files. Refresh the desktop database and Folio. Removing integrations leaves your library intact.
