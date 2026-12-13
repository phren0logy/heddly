# Heddly Flatpak for Linux x86-64

[Download the Flatpak and its SHA-256 checksum](https://github.com/phren0logy/heddly/releases/tag/v0.10.0) into the same directory. The bundle provides Heddly’s keyboard-driven terminal picker and command-line interface. It works offline with a separate local library.

## Install

Use a Linux desktop with Flatpak and a terminal emulator. Run these commands from the download directory.

```sh
sha256sum -c Heddly-0.10.0-x86_64.flatpak.sha256
flatpak install --user ./Heddly-0.10.0-x86_64.flatpak
flatpak run io.github.phren0logy.Heddly
```

The bundle points to Flathub for Freedesktop Platform 25.08. Allow Flatpak to install the runtime if prompted. The app itself comes from GitHub. You can also open **Heddly** in your desktop launcher. If the launcher cannot start terminal apps, use the last command above.

First launch creates a private library. Select **Tag a file or link**, paste an absolute path under Documents or a web address, and follow the keyboard hints. Press **Esc** to cancel. To use the CLI after first launch, pass a subcommand.

```sh
flatpak run io.github.phren0logy.Heddly tag url https://example.org/ home/kitchen
flatpak run io.github.phren0logy.Heddly find home
```

## Permissions and data

The app can read Documents and write its own data. It requests no network access or unrestricted home access. Opening an item hands it to the desktop. To grant another directory for one session, use a read-only path.

```sh
flatpak run --filesystem="$HOME/Projects:ro" io.github.phren0logy.Heddly
```

Items outside the permitted folders can appear unavailable next time. The database normally lives at `~/.var/app/io.github.phren0logy.Heddly/data/heddly/library.db`. It is separate from the native library. Installing or uninstalling the bundle does not migrate tags.

Choose the [native Linux build](../desktop/README.md) for Omarchy’s **Super+Y**, automatic Tailscale sync, Dashtext integration, clipboard actions and suggestion review. The Flatpak does not run native helpers or a background service.

For upgrades, download and verify the next bundle and install it with `flatpak install --user --or-update ./FILENAME.flatpak`. To remove the application while retaining its data, run `flatpak uninstall --user io.github.phren0logy.Heddly`.

## Build and test

Use an x86-64 Linux host with Rust, a C compiler, Python 3.11 or later, Flatpak and the Flathub remote. The script packages a native release binary, so run the sandbox test on every build to check runtime compatibility. The test downloads the runtime in a disposable user installation and exercises first launch, the icon, keyboard cancellation, file permissions and tagging.

```sh
flatpak install --user flathub org.freedesktop.Platform//25.08
bash integrations/flatpak/build.sh
python3 integrations/flatpak/check.py target/flatpak/Heddly-0.10.0-x86_64.flatpak
```

Output goes to `target/flatpak/`. The bundle includes Heddly’s MIT license and the locked dependencies’ notices in `/app/share/licenses/io.github.phren0logy.Heddly/`.
