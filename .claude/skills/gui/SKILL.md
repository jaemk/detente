---
name: gui
description: Run, see, and drive the detente app on a virtual X display (Xvfb) on Linux, and run the acceptance suite. Use to check a GUI change in the real app, take screenshots of it, reproduce a UI bug, or add an acceptance scenario.
---

# Running the app on a virtual display

The app is a gpui window. On a Linux machine without a desktop (or to keep it off the user's
desktop), it runs on Xvfb, draws with Mesa's software Vulkan driver, and is driven by its
socket commands and by synthesized X input. Two committed scripts do all of it:

- `scripts/acceptance.sh [SCENARIO...]`: the acceptance suite (below).
- `scripts/gui.sh COMMAND`: start, drive, and screenshot the app by hand. Its header lists the
  commands.

Prefer a GUI test in `crates/detente-gui/tests/` (gpui's headless test platform) for behavior;
use these for what only the real window shows: layout, drawing, focus, real key input, and the
whole path from the CLI or an agent to pixels.

## Setup

Packages (Debian/Ubuntu names):

```sh
sudo apt install xvfb x11-utils xdotool scrot imagemagick mesa-vulkan-drivers jq python3 libxtst6
```

That gives `Xvfb`, `xdpyinfo` and `xev` (x11-utils), `xdotool`, `scrot`, `convert`, the lavapipe
Vulkan driver (`/usr/share/vulkan/icd.d/lvp_icd.json`), and libXtst for `scripts/xkey.py`.
`scripts/gui.sh start` checks for them and names what is missing. No display needs to be
running: `gui.sh start` starts Xvfb on `GUI_DISPLAY` (default `:99`) when nothing answers there,
and the acceptance suite starts its own on `:98`.

## The acceptance suite

```sh
bash scripts/acceptance.sh             # every scenario
bash scripts/acceptance.sh diff pull   # some
```

It builds `detente`, makes a fixture repository under `local/acceptance/repo`, starts Xvfb at
1600x1000 (windows open at 1400x860), and for each scenario starts `detente serve` with its own
socket, sends commands with `detente send` (a hidden command taking one ARCH-6 command as JSON
and printing its outcome), presses keys, and checks outcomes with jq. It prints `ok` or
`FAILED` per check and exits 1 on a failure.

Checks only cover what commands can read. Screenshots cover the rest: after a run, read
`local/acceptance/report.md`, which lists each screenshot with what it should show, and look at
each PNG (the Read tool shows images). A screenshot that does not match is a failure to report
or fix, the same as a failed check.

Nothing reaches GitHub: the app runs with `GUI_OFFLINE=1` (below), and pull requests are opened
with `open_pr` and a pull request written in the script, so writes (marking files viewed) fail
with "no GitHub token" and show the refusal path.

To add a scenario, add a `scenario_NAME` function to `scripts/acceptance.sh` and its name to
`all`. Use `gui send` for commands, `check DESCRIPTION "$json" JQ_FILTER` for outcomes,
`focus` then `key KEYS` for key bindings, and `shot NAME "what it should show"` for screenshots.

## Driving it by hand

```sh
bash scripts/gui.sh start                       # build, start Xvfb if needed, start the app
bash scripts/gui.sh cli open src/lib.rs:40-52   # any `detente` command, against this app
bash scripts/gui.sh cli review 34               # a real pull request (uses your gh token)
GUI_CWD=../other bash scripts/gui.sh cli review 7   # `cli` runs there, not in this repository
bash scripts/gui.sh send '{"command":"get_layout"}'
bash scripts/gui.sh click 900 600               # screen coordinates; gives keyboard focus
bash scripts/gui.sh drag 133 248 180 317        # press at one position, release at another
bash scripts/gui.sh key F8 alt+v                # X keysym names, modifiers joined with +
bash scripts/gui.sh shot NAME                   # -> local/gui/NAME.png; then Read it
bash scripts/gui.sh windows                     # id, position, size, title
bash scripts/gui.sh log
bash scripts/gui.sh stop
```

State (socket, pids, log, screenshots) is in `local/gui/` (`GUI_STATE` changes it). The app has
its own socket there, so it never takes commands meant for the user's own detente. Set
`GUI_OFFLINE=1` before `start` to keep it off GitHub. Without it, `cli review` and marking files
viewed use the user's real token: viewed marks change on GitHub, so put them back.

## Things that go wrong

- **Black screenshot**: the first frame is not drawn yet. `gui.sh shot` retries for up to 6s
  until the image is not all black, and says so if it stays black.
- **Keys do nothing**: with no window manager, the window gets keyboard focus only from a
  click. Click inside the window first (`gui.sh click`, or `focus` in the suite), on something
  that does not change what you are testing (e.g. the editor area).
- **F keys arrive as alt-F keys**: `xdotool key F8` (3.2016 builds) presses Alt with function
  keys under Xvfb's keymap, so they miss their bindings. `gui.sh key` uses `scripts/xkey.py`
  (XTEST through libXtst) instead; do not call `xdotool key` directly. `xev -event keyboard`
  shows what a window receives (`state 0x8` is Alt).
- **The app reached GitHub when it should not have**: `gh auth token` finds the user's token
  through the system keyring even with an empty `GH_CONFIG_DIR`. `GUI_OFFLINE=1` puts a `gh`
  that always fails first on the app's PATH, unsets `GH_TOKEN` and `GITHUB_TOKEN`, and points
  `DBUS_SESSION_BUS_ADDRESS` at nothing so the keychain token (`detente auth`) is out of reach. It
  holds for `gui.sh cli` too, which refuses to run once the app ended (its last window closed), as
  the command would then start another without it: `gui.sh start` again.
- **Window cut off**: windows open at 1400x860. A display smaller than that (e.g. an Xvfb at
  1280x800) clips them; start Xvfb at 1600x1000 or larger.
- **`display :98 is in use`**: a previous suite run was killed. Stop that Xvfb, or set
  `ACCEPTANCE_DISPLAY` to a free display.
