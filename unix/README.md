# LiteCUA for Linux and macOS (preview)

`unix/` builds `lite-control` for Linux (X11) and macOS. It speaks the same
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
| `main` (仅前台) | Apps on your own screen. Clicks and keys go through a second X input master ("LiteCUA"), so your mouse and keyboard focus stay where they are. A covered window only takes clicks (XSendEvent). | Per-process CGEvents posted to the app's pid with the window id stamped in, plus Accessibility (AXPress / AXValue). The app does not need to be in front. |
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
lite-control control stop|pause|resume          # user stop / pause for the agent
lite-control windows | status | stop
```

## Environment

- `LITECUA_WORK_SIZE` work screen size, default `1440x900`.
- `LITECUA_WORK_WM` window manager on the Linux work screen (openbox, xfwm4, metacity, fluxbox, twm; first found is used). `none` runs without one.
- `LITECUA_ALLOW_XWAYLAND=1` allow `main` mode in a Wayland session (X11 apps only).
- `LITECUA_HOST_DISPLAY` / `LITECUA_HOST_XAUTHORITY` the user's own display, when the caller has pointed `DISPLAY` at the work screen (Hermes Lite does this in work mode).

Clicks on Linux leave 30 ms between press and release, because toolkits that read input once per frame (GPUI, Electron) drop a press and release that arrive together.

## Permissions

- Linux: an X11 session. Xvfb (`xvfb` package) for the work screen. A window manager is optional.
- macOS: System Settings › Privacy & Security › **Accessibility** and **Screen & System Audio Recording** for the app that starts `lite-control` (Hermes Lite). Screen capture uses ScreenCaptureKit on macOS 14+ and the legacy API otherwise.

## Checking it on a Mac

1. `cargo build --release` in `unix/`, then `./target/release/lite-control status`.
2. Open TextEdit with a new document and put another app in front of it.
3. `LITE_CONTROL_MODE=main ./target/release/lite-control --gateway call list_windows '{}'` and note TextEdit's `window_id` and `pid`.
4. `... call get_window_state '{"pid":PID,"window_id":WID,"screenshot_out_file":"/tmp/te.png"}'` and open `/tmp/te.png`. You should see TextEdit even though it is behind.
5. `... call type_text '{"pid":PID,"window_id":WID,"text":"hello 你好"}'`. The text should appear in TextEdit while the other app stays in front.
6. `./target/release/lite-control display open`, then with `LITE_CONTROL_MODE=work` run `get_window_state` again. TextEdit should move to the virtual display and `lite-control frame 960 /tmp/f.png` should show it.
7. `./target/release/lite-control display close` moves it back.
