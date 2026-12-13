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

## Plan for the remaining desktop checks

Keep the default commands offscreen and outside CI. Add an explicit live mode to the same runners only after the isolation checks below pass. Proposed commands are `./test-desktop --live` and `.\test-desktop.ps1 -Live`. Neither option exists yet.

### 1. Mac panel lifecycle and pasteboard diagnostics

The second close timed out even with an empty picker. The offscreen test skipped the step that puts the panel into AppKit’s window list when reopening it. The first close reached `windowWillClose`, but the second did not. In the direct file case the save had already reached the database when the test timed out. The installed picker already brings the panel forward on each invocation.

The regression test puts a fully transparent panel behind other windows with mouse input disabled. It reuses one picker for ten files. For each file, stage `first`, cancel, reopen the same file, check that the edit is empty, then save `second`. Each close must release the session and stop the worker. The CLI checks that all ten files have only `second`. The separate Finder service cases still test cancellation and saving independently.

On the test Mac, each Finder service case printed `sandbox_extension_consume failed: 1 (Operation not permitted)`. A standalone AppKit program reproduced it without Heddly. Write a temporary file URL as an `NSURL` to `NSPasteboard.withUniqueName()`, then call `readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true])`. The warning appeared during the read and the returned URL matched. Empty and direct file requests produced no warning. Leave it visible. A missing URL, wrong file or failed edit still fails the test. The private pasteboard result does not establish how a live Finder menu behaves.

### 2. Make live runs safe and repeatable

Use a disposable login or a restorable desktop virtual machine. Test on a real Mac for Spaces and a real Omarchy session for Hyprland. Finder and Explorer can start a different process with a different environment. A temporary database in the launching terminal alone cannot guarantee isolation.

- Before sending input, verify the test account, expected build, disabled sync and disposable database from the receiving process. Abort if any cannot be confirmed. Use synthetic files only. Never quit the user's copy, change system permissions or overwrite existing shortcuts.
- Scope input to the test desktop and expected window. Stop on unexpected focus. Give each step a deadline. On failure or interruption, remove test registrations and files, stop test processes and verify cleanup. Prove this by interrupting a run.
- Print a short result per check with the platform, build, failed step and elapsed time. Distinguish a missing permission or unavailable desktop from a pass. Keep paths, clipboard content and screenshots out of logs.

### 3. Exercise real desktop behavior

Start with one end-to-end Mac run, then reuse the same scenarios on Windows and Omarchy. Automate through native desktop controls where available. If the OS prevents observation, report the specific step for a person to verify.

| Scenario | Pass condition |
| --- | --- |
| Shortcut available and occupied | Super+Y, Option+Y or Ctrl+Alt+Y opens one focused picker. With a test app holding the key or a conflicting compositor binding, Heddly leaves it alone and remains reachable from the launcher, menu or tray. Release the conflict and retest after restarting the test copy. |
| File menu | Invoke **Tag in Heddly** from Finder or Explorer, including the Windows 11 extended menu where applicable. A Unicode filename with spaces and special characters reaches the correct file. Escape leaves it unchanged. Reopen and save exactly one tag. Verify by CLI. |
| Focus and return | Switch workspaces with a partial query and staged edit. Summon again, type and confirm the same picker receives input without losing either value. Dismiss and verify focus returns to the invoking app. Repeat with a second display when available. |
| Install and rollback | In the disposable environment, install the previous pilot, upgrade, then roll back. At each step verify the icon, one working menu action, shortcut behavior and unchanged test assignments. After removal, check for stale registrations and workers. |

Run the live checks before a desktop release or after changing the picker, launcher or installer. Keep the fast offscreen runs for everyday work. A wrong file, lost edit, unintended write or failed cleanup blocks release on the affected platform.
