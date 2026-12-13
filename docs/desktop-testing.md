# Test the native desktop

From the repository root, run the command for the machine you want to test. The scripts build from your checkout. You do not need to install Heddly or quit a running copy.

| Desktop | Command | Requirements |
| --- | --- | --- |
| Linux | `./test-desktop` | Rust, a C toolchain and Python 3.11+. On Omarchy also install Sway, wtype, jq and Quickshell (`qs`). |
| macOS 13+ | `./test-desktop` | Rust, Python 3 and Xcode Command Line Tools with Swift. Run from a logged-in desktop session. |
| Windows x64 | `.\test-desktop.ps1` | Windows PowerShell 5.1, Rust for MSVC, Visual Studio C++ Build Tools and the 64-bit .NET Framework. |

These checks run on demand, outside CI and `cargo test`. The first build may download dependencies. Rerun the same command to reuse the build in `target`. A failure stops the run with a nonzero exit code. On Linux, `SKIP Omarchy overlay` means the shell was absent and only the generic checks ran.

## What a pass covers

- **Linux** drives the terminal picker through a private terminal, exercises concurrent changes, cancellation and file repair, and tests desktop install, upgrade, rollback and removal in temporary homes.
- **Omarchy** sends Super+Y inside a private Sway session with no physical inputs. It tests the launcher, picker, shortcuts, theme and language changes, and review with simulated apps and a simulated keypad.
- **macOS** checks the bundle signature, icons and Finder service declaration. It passes a file URL through a private pasteboard to the service, then checks focus, cancellation, saving, suggestion toggles and unavailable suggestions offscreen.
- **Windows** delivers the hotkey notification inside the test process, checks pending edits and cancellation, and runs the Explorer command on a Unicode path with spaces and special characters. A temporary registry key under `HKCU\Software\HeddlyTest-<id>` exercises registration, protection of customizations and removal.

The tests use disposable libraries and leave the installed app, real clipboard and system shortcuts alone. They do not start a sync exchange. They cannot tell you whether another app owns a shortcut, whether a live Finder or Explorer menu is visible, or how a window behaves across desktop spaces. Check those separately before release using the [Mac](../integrations/macos/README.md) and [Windows](../integrations/windows/README.md) pilot guides.
