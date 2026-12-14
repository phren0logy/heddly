# Review keypad support

The shared Omarchy picker can send up to five numbered suggestions to a trusted
local program. Key presses toggle the same staged selections as Alt+1 through
Alt+5. Enter in the picker saves and Esc discards. The device cannot request
either action. Applications keep using [the shared picker](app-integration.md#shared-picker).

## Setup

Support is off by default. For MasterHUB, use its direct helper. After installing
it, put the absolute executable path on one line in
`$XDG_CONFIG_HOME/heddly/review-helper` (default `~/.config/heddly/review-helper`).
For example, a user named alex might put this in the file.

```text
/home/alex/.local/bin/omarchy-masterhub-heddly
```

The picker runs the program as your user without arguments or shell expansion.
Only configure a helper you trust. The shell process's `HEDDLY_REVIEW_HELPER`
environment variable overrides the file. Setting it on the calling app has no effect.
Remove the file and any override to disable. Open a new review after changing helpers.

## Private pipe protocol

One child runs during a visible, focused review with suggestions. Read one UTF-8
JSON object per line from stdin. The first slot is 1. Labels keep their order.
A locked slot is already assigned or typed. Only suggested labels and their
selection state are sent. The protocol omits document text, target, typed prefix
and other assignments.

```json
{"version":1,"revision":7,"slots":[{"label":"Finance","checked":false,"locked":false}]}
```

Write a single line to stdout and flush on a physical press. Suppress key repeats.

```json
{"version":1,"revision":7,"toggle":1}
```

Wait for the next snapshot before sending another toggle. Stale revisions,
extra fields, invalid numbers and protected slots are ignored. Clear the device
on EOF or termination. Losing focus, composing text with an input method,
saving or hiding the picker ends the connection. A helper failure leaves
keyboard and mouse review available. Check the compositor lock independently
and clear the display on lock or uncertainty. Some shells expose no lock flag
to overlays.

## Optional Linux socket adapter

For a separate device process, configure the absolute path of
[heddly-review-socket](../integrations/omarchy/heddly-review-socket) as the
helper instead. It is a shell shim for `heddly review-socket`, so `heddly` must be on
the picker's PATH. It accepts one client on the Unix stream
socket `$XDG_RUNTIME_DIR/heddly/review.sock`. The directory is private (0700)
and the socket is owner-only (0600). **Any process running as your user can
connect first, read these labels and stage toggles.** Prefer the private pipe
when possible.

Each snapshot adds a random `session` string. Echo that value alongside
`version`, `revision` and `toggle`. It prevents accidental replay across reviews.
A disconnect ends the adapter. Start fresh on the next connection. On Hyprland
the adapter checks Omarchy's session lock before sending labels or accepting a
toggle. Device clients must still clear their own displays on lock.

## Testing

With a release build, run `bash integrations/omarchy/check.sh` in the repository.
It uses a private headless Sway display and disposable data. Set
`HEDDLY_TEST_HELPER` to the absolute path of the MasterHUB repository's
`tests/heddly_device.py` to substitute its simulated keypad and real helper
for the built-in fixtures.
