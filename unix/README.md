# LiteCUA for Linux and macOS (preview)

> **Status:** Linux was tested on Xvfb/Xephyr with openbox and GTK4 apps. macOS has only been compiled (`cargo check --target aarch64-apple-darwin`); it has not been run on a real Mac yet. See "Checking it on a Mac" below.

`unix/` builds `lite-control` for Linux (X11, and X11 apps under Wayland through XWayland) and macOS. It speaks the same
gateway protocol as the Windows engine in `native/` (`--gateway serve|mcp|call|status|stop`,
the same 22 tool names in `gateway.json`, the same `s{rev}:{index}` element tokens,
the same `screenshot_out_file` handling and error codes), so Hermes Lite calls one
interface on every platform. The Windows engine is not changed.

The background-input recipes follow [trycua/cua](https://github.com/trycua/cua)
(`cua-driver`), MIT licensed, Copyright (c) 2025 Cua AI, Inc. They were rewritten in
Rust here; no Swift or Python code was copied verbatim.

## Build

```bash
cd unix
cargo build --release            # Linux
cargo build --release --target aarch64-apple-darwin   # macOS (on a Mac)
```

The binary is `target/release/lite-control`.

## Modes (`LITE_CONTROL_MODE`)

| Mode  | Linux | macOS |
|-------|-------|-------|
| `main` (仅前台) | Apps on your own screen. Clicks and keys go through a second X input master ("LiteCUA"), so your mouse and keyboard focus stay where they are. A covered window takes synthetic events where its toolkit accepts them, and otherwise answers `window_covered`. Elements come from AT-SPI (press and set value without input events). Window-manager chords such as super or alt+tab are refused (`wm_chord_unavailable`); alt+F4 asks the window to close. | cua's background recipes: per-process events posted to the app's pid with the window id stamped in, focus without raise before a click, the exact key window before keys, Accessibility first (AXPress, AXSelectedText, AXValue, pop-up items). The app does not need to be in front. |
| `smart` | Like `main`, and tries to move the window to the work screen. | Like `main`, and parks the window on the virtual display when it can. |
| `work` (工作屏) | A private Xvfb display. Only apps launched there are visible to the agent. `bring_to_front` is refused (`work_screen_only`). | A CGVirtualDisplay. Windows are moved there instead of being minimized, and stay live, so a preview can show them. |

## Work screen lifetime

Closing an X display ends every app on it, so on Linux the engine never closes the work screen while apps are open there:

- `display close` refuses with `work_screen_busy` and lists the apps. The agent closes them, or the caller passes `--force` after warning the user.
- `stop`, Hermes Lite quitting, or a long idle give the mouse and windows back but keep the work screen while apps are open. Once the last one closes, the screen and the engine go away.
- On macOS removing the virtual display moves its windows to the main display, so apps keep running either way.

## Lite-only verbs

```bash
lite-control display open|close|env [--shell]   # work screen (Linux Xvfb / macOS virtual display); close [--force]
lite-control launch PROGRAM ARGS...             # start an app on the work screen
lite-control frame [MAX] [OUT.png]              # current work-screen or target frame for a preview, plus status
lite-control peek                               # status only (pause/stop state, work display, target windows)
lite-control control stop|pause|resume [SESSION]  # user stop / pause, for one chat (LITE_CONTROL_SESSION)
lite-control watch-escape                        # exits when Esc is pressed on the real keyboard
lite-control permissions [--request]             # macOS permissions; --request shows the prompts
lite-control windows | status | stop
```

## Environment

- `LITECUA_WORK_SIZE` work screen size, default `1440x900`.
- `LITECUA_WORK_WM` window manager on the Linux work screen (openbox, xfwm4, metacity, fluxbox, twm; first found is used). `none` runs without one.
- `LITECUA_NO_XWAYLAND=1` refuse `main` mode in a Wayland session. By default it is allowed and reaches X11 (XWayland) apps only.
- `LITECUA_HOST_DISPLAY`, `LITECUA_HOST_XAUTHORITY`, `LITECUA_HOST_WAYLAND_DISPLAY`, `LITECUA_HOST_XDG_SESSION_TYPE` the user's own session, when the caller has pointed the shell at the work screen (Hermes Lite does this in work mode and also sets `GDK_BACKEND=x11`, `QT_QPA_PLATFORM=xcb`, `SDL_VIDEODRIVER=x11`).

Clicks on Linux leave 30 ms between press and release, because toolkits that read input once per frame (GPUI, Electron) drop a press and release that arrive together.

## Permissions

- Linux: an X11 or XWayland session. Xvfb (`xvfb` package) for the work screen. A window manager is optional. Elements need the accessibility bus (`at-spi2-core`, on by default in GNOME and KDE); without it the agent works from screenshots.
- macOS: System Settings › Privacy & Security › **Accessibility** and **Screen & System Audio Recording** for the app that starts `lite-control` (Hermes Lite), and **Input Monitoring** for the Esc stop. `lite-control permissions` reports all three. Screen capture uses ScreenCaptureKit on macOS 14+ and the legacy API otherwise.

## Esc

`watch-escape` returns once Esc is pressed on a real keyboard. Keys the agent sends do not count: on Linux events from XTEST devices are ignored, and on macOS the agent posts to apps directly and posted events carry their sender's pid. Hermes Lite runs it while the agent controls the main screen and stops the chat when it returns, like the Esc notice on Windows.

## Checking it on a Mac

1. `cargo build --release` in `unix/`, then `./target/release/lite-control status`.
2. Open TextEdit with a new document and put another app in front of it.
3. `LITE_CONTROL_MODE=main ./target/release/lite-control --gateway call list_windows '{}'` and note TextEdit's `window_id` and `pid`.
4. `... call get_window_state '{"pid":PID,"window_id":WID,"screenshot_out_file":"/tmp/te.png"}'` and open `/tmp/te.png`. You should see TextEdit even though it is behind.
5. `... call type_text '{"pid":PID,"window_id":WID,"text":"hello 你好"}'`. The text should appear in TextEdit while the other app stays in front.
6. `./target/release/lite-control display open`, then with `LITE_CONTROL_MODE=work` run `get_window_state` again. TextEdit should move to the virtual display and `lite-control frame 960 /tmp/f.png` should show it.
7. `./target/release/lite-control display close` moves it back.
