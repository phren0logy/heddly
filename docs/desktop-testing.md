# Test the native desktop

From the repository root, run the command for the machine you want to test. The scripts build from your checkout. You do not need to install Heddly or quit a running copy.

| Desktop | Command | Requirements |
| --- | --- | --- |
| Linux | `./test-desktop` | Rust, a C toolchain and Python 3.11+. On Omarchy also install Sway (including `swaymsg`), wtype, jq, foot, GIO and Quickshell (`qs`). |
| macOS 13+ | `./test-desktop` | Rust, Python 3 and Xcode Command Line Tools with Swift. Run from a logged-in desktop session. |
| Windows x64 | `.\test-desktop.ps1` | Windows PowerShell 5.1, Rust for MSVC, Visual Studio C++ Build Tools and the 64-bit .NET Framework. |

These checks run on demand, outside CI and `cargo test`. The first build may download dependencies. Rerun the same command to reuse the build in `target`. A failure stops the run with a nonzero exit code. On Linux, `SKIP Omarchy overlay` means the shell was absent and only the generic checks ran.

## What a pass covers

- **Linux** drives the terminal picker through a private terminal, exercises concurrent changes, cancellation and file repair, and tests desktop install, upgrade, rollback and removal in temporary homes.
- **Omarchy** sends Super+Y inside a private Sway session with no physical inputs. It launches an installed desktop entry through GIO, checks another command keeps an occupied shortcut, stages an edit, dismisses the panel and resumes it across two workspaces on a second virtual display. A terminal must receive text after dismissal. Theme, language, app and simulated keypad checks run in the same private session.
- **macOS** checks the bundle signature, icons and Finder service declaration. It passes a file URL through a private pasteboard to the service, then checks focus, cancellation, saving, suggestion toggles and unavailable suggestions offscreen.
- **Windows** delivers the hotkey notification inside the test process, checks pending edits and cancellation, and runs the Explorer command on a Unicode path with spaces and special characters. A temporary registry key under `HKCU\Software\HeddlyTest-<id>` exercises registration, protection of customizations and removal.

The tests use disposable libraries and leave the installed app, real clipboard and system shortcuts alone. They do not start a sync exchange. They cannot tell you whether another app owns a shortcut, whether a live Finder or Explorer menu is visible, or how a window behaves across desktop spaces. Check those separately before release using the [Mac](../integrations/macos/README.md) and [Windows](../integrations/windows/README.md) pilot guides.

## Plan for the remaining desktop checks

The default tests stay offscreen. The optional isolation checks below prepare for testing a visible picker. All three modes run outside CI.

### 1. Mac panel lifecycle and pasteboard diagnostics

The second close timed out even with an empty picker. The offscreen test skipped the step that puts the panel into AppKit’s window list when reopening it. The first close reached `windowWillClose`, but the second did not. In the direct file case the save had already reached the database when the test timed out. The installed picker already brings the panel forward on each invocation.

The regression test puts a fully transparent panel behind other windows with mouse input disabled. It reuses one picker for ten files. For each file, stage `first`, cancel, reopen the same file, check that the edit is empty, then save `second`. Each close must release the session and stop the worker. The CLI checks that all ten files have only `second`. The separate Finder service cases still test cancellation and saving independently.

On the test Mac, each Finder service case printed `sandbox_extension_consume failed: 1 (Operation not permitted)`. A standalone AppKit program reproduced it without Heddly. Write a temporary file URL as an `NSURL` to `NSPasteboard.withUniqueName()`, then call `readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true])`. The warning appeared during the read and the returned URL matched. Empty and direct file requests produced no warning. Leave it visible. A missing URL, wrong file or failed edit still fails the test. The private pasteboard result does not establish how a live Finder menu behaves.

### 2. Make live runs safe and repeatable

Start with the private rehearsal. It works under your usual account and needs no Heddly installation. The optional modes need Python 3.9+ (on Windows, `py -3` or `python.exe`). Linux requires the Omarchy shell and Quickshell. The rehearsal uses Sway with no physical inputs.

| Mode | Omarchy and macOS | Windows PowerShell |
| --- | --- | --- |
| Rehearse privately | `./test-desktop --check-live` | `.\test-desktop.ps1 -CheckLive` |
| Show the test picker | `./test-desktop --live` | `.\test-desktop.ps1 -Live` |

**Rehearsal** interrupts a private picker after it identifies its library and checks cleanup. It then starts fresh and searches for a synthetic file. On Mac and Windows it also sends a second file named `Café & 100% 範例.txt` through the Finder service callback or the Windows file argument parser. It stages a tag and a partial query, calls the picker again and continues typing. The CLI must see no edit after cancellation and exactly one tag on the intended file after a second run saves. These calls exercise the app side of the integration without clicking the operating system's menu.

**Visible mode** requires an existing disposable desktop login named `heddly-test`. Use a separate account or a restorable virtual machine with that account. Sign in graphically, open a terminal in that account’s checkout, run the command and leave focus on the picker. Use Hyprland on Omarchy. The runner checks the operating system account, so setting a different username in the environment does not enable this mode. It never creates an account, changes permissions or installs anything.

Both modes stage a test build, verify the CLI digest and disable sync in a fresh library. Before applying a query, the runner checks that the picker sees the unique filename seeded for that run. The test uses the picker's own controls. It sends no global keys, opens no documents and registers no shortcuts or file actions. Visible mode checks focus before entering the query and before dismissal. Losing focus or hitting a deadline fails the check.

Each result shows the platform, a short CLI build hash, the step and elapsed time since launch. Exit 0 means the selected checks passed, 1 means a check failed, 2 means a prerequisite blocked the run, and 130 reports an interruption handled by the runner. A blocked live run says nothing about visible behavior. If the build fails, run the regular desktop command to see compiler diagnostics.

### 3. Exercise real desktop behavior

For routine testing without disturbing the current desktop, use the default command and the private rehearsal. Neither requires a new account. The private Sway session has its own display sockets and no physical keyboard or mouse. The Mac and Windows tests drive their own controls offscreen. A different workspace on your everyday desktop can still take keyboard focus.

To test rollback, build a **trusted** earlier checkout on the same machine first. From the current checkout, pass the previous checkout directory. This runs binaries from that directory, so never use an untrusted download.

| Platform | Build from the previous checkout | Test from the current checkout |
| --- | --- | --- |
| Omarchy | `cargo build --release --locked` | `./test-desktop --previous ../previous` |
| Mac | `bash integrations/macos/build.sh` | `./test-desktop --previous ../previous` |
| Windows | `.\integrations\windows\build.ps1` | `.\test-desktop.ps1 -Previous ..\previous` |

Omarchy installs the previous package in a temporary home, upgrades, rolls back and removes it. Each installed launcher is exercised with the current test shell. Mac and Windows stage production files in temporary folders, keep the original as a backup and restore it. The tests check the icon, the Finder service declaration and Mac worker or the Explorer command under a disposable registry key. The CLI verifies that the same item ID and tags survive the package swaps on Mac and Windows. The user's apps stay installed throughout.

**Still requires an isolated interactive desktop.** For visible shell menus, system shortcut ownership, physical display behavior and activation across Spaces, use a disposable machine or virtual machine with its own input and no shared clipboard or personal files. Use the guest's desktop for the checks below. The visible runner checks the picker itself. It does not drive Finder, Explorer or a global keyboard. Keep any unobserved steps pending.

| Scenario | Pass condition |
| --- | --- |
| Shortcut available and occupied | Super+Y, Option+Y or Ctrl+Alt+Y opens one focused picker. With a test app holding the key or a conflicting compositor binding, Heddly leaves it alone and remains reachable from the launcher, menu or tray. Release the conflict and retest after restarting the test copy. |
| File menu | Invoke **Tag in Heddly** from Finder or Explorer, including the Windows 11 extended menu where applicable. A Unicode filename with spaces and special characters reaches the correct file. Escape leaves it unchanged. Reopen and save exactly one tag. Verify by CLI. |
| Focus and return | Switch workspaces with a partial query and staged edit. Summon again, type and confirm the same picker receives input without losing either value. Dismiss and verify focus returns to the invoking app. Repeat with a second display when available. |
| Install and rollback | In the disposable environment, install the previous pilot, upgrade, then roll back. At each step verify the icon, one working menu action, shortcut behavior and unchanged test assignments. After removal, check for stale registrations and workers. |

Run the live checks before a desktop release or after changing the picker, launcher or installer. Keep the fast offscreen runs for everyday work. A wrong file, lost edit, unintended write or failed cleanup blocks release on the affected platform.
