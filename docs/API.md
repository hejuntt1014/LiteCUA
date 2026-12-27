# LiteCUA from an agent or script

Run the Windows executable on the logged-in computer. Local clients launch `LiteCUA.exe mcp` over stdin and stdout. No web server, API key, Python or Node.js runtime is needed for normal use. The [skill](../skills/litecua/SKILL.md) gives the agent an operating procedure.

## Setup commands

Setup follows the Windows display language. Use `LiteCUA.exe setup --lang en` or `--lang zh` for one launch. With PowerShell 5.1 or later, the [installer](../install.ps1) accepts `-Client`, `-Version`, `-DryRun` and `-InstallDriver`. It uses published releases, including previews. A pinned tag selects a specific version. The SHA-256 check comes from the GitHub release asset record. The Windows app is unsigned.

```powershell
.\LiteCUA.exe clients
.\LiteCUA.exe install detected --dry-run
.\LiteCUA.exe install codex
.\LiteCUA.exe update all
.\LiteCUA.exe uninstall codex
.\LiteCUA.exe doctor
.\LiteCUA.exe help
```

`install`, `update` and `uninstall` accept `codex`, `claude`, `opencode`, `dsh`, `detected` or `all`. The GUI's Connect button installs the same integration. Use `--dry-run` to inspect paths and conflicts. For an isolated test use `--home ABSOLUTE_DIRECTORY`. The installer puts a stable copy in `%LOCALAPPDATA%\LiteCUA\bin\LiteCUA.exe`. Keep the downloaded exe if you want a separate copy. To update, close active tasks and use a newer download. Restart the host after configuration changes.

| Client | Default user MCP configuration | Skill root |
| --- | --- | --- |
| [Codex](https://developers.openai.com/codex/mcp/) | `~/.codex/config.toml` | `~/.agents/skills` |
| [Claude Code](https://code.claude.com/docs/en/mcp) | `~/.claude.json` | `~/.claude/skills` |
| [OpenCode](https://opencode.ai/docs/mcp-servers/) | `~/.config/opencode/opencode.jsonc` or `opencode.json` | `~/.agents/skills` |
| [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/subsystems/mcp.md) | `~/.dsh/cordis.patch.yml` | `~/.agents/skills` |

Client-specific roots such as `CODEX_HOME`, `CLAUDE_CONFIG_DIR`, `OPENCODE_CONFIG` and `DSH_HOME` are read from the launching environment. OpenCode v2 uses `mcp.servers`. Existing flat OpenCode tables keep their original layout. DSH needs a release supporting home-level Cordis patches and the MCP client plugin. A shared skills directory can expose the skill to more than one agent. Installing an MCP server is a separate per-client operation.

Uninstall removes the managed client entry. Other clients keep their shared skill until disconnected. Edited skills and unknown server definitions are preserved. To remove the program entirely disconnect clients, optionally remove the shared display driver in setup, close the program, then remove your LiteCUA download and local LiteCUA application directory. `licenses` writes the included notices there.

`diagnose` checks the display without opening it. `driver-install`, `driver-restart`, `driver-repair` and `driver-uninstall` are local setup commands, require elevation and are unavailable through MCP. Use repair only when offered for an incompatible driver. The driver is also used by Hermes Lite.

## MCP tools

Use one active workspace per interactive desktop. `workspace_busy` means another session owns the desktop. Meanwhile `windows` still works and `status` answers with `busy: true`. After it finishes, start your session and observe again before sending input. A screen opened without an owner process or host session can be closed by any session with `stop`, which returns its windows. `worker_busy` means the engine could not accept the request while processing another command. Check its status when the command finishes. MCP sessions are assigned by the server. The work screen opens on `start`, not on connecting or discovering tools.

| Tool | Arguments and behavior |
| --- | --- |
| `status` | Read the current session, capabilities and display state. |
| `windows` | Filter by optional `app` (executable name). Check `display`, `enabled` and `owner_window` when matching a dialog. Set `titles: true` only when needed. |
| `start` | Defaults to `mode: "work"`. Use `mode: "window"` to start in place. Optional `pointer` is `"independent"` (default) or `"shared"` for in-place windows. Repeating start preserves bindings. |
| `use_window` | `raise: true` with `placement: "here"` restores a minimized window and brings it forward without activating it. Use `pid` and `window` from one row. Mix `placement: "work"` and `placement: "here"` in one session. The former opens the work display as needed and accepts `fit: true`. The latter leaves the window wherever it is. Recapture if `viewport_changing` is true. |
| `capture` | Choose `window` or `display: "virtual"`. The response contains text metadata and an inline image. |
| `observe` | Fresh geometry and a revision for `window` or `display: "virtual"` without pixels. Use in a verified batch and recapture to check results. |
| `inspect` | `window` and optional `labels: true`. Add `image: true` (CLI `--output ABSOLUTE_NEW.png`) for field IDs, actions, state and an image sharing one revision. `tree: true` (CLI `--tree`) adds the control hierarchy including static labels. Check `tree.truncated` at the 512-node or 40-level limit. Use the linked field ID for input. Actionable controls appear in both lists, so request the tree only for static text or hierarchy. Filter long lists and web pages with `role` (comma-separated, such as `Button,Edit,Hyperlink`) or `name_contains` (CLI `--name-contains`). A filter searches up to 6000 controls and 100 levels, and also lists links and menu items that can be invoked. `matched` above the number of fields means that some matches are off screen or cannot be operated. `truncated` means the search stopped early. |
| `read` | `window, revision, field` from inspection. For a visible grid cell supply zero-based `row, column`. Some grids, such as Excel, count their headers as row and column 0, so check the returned `cell` name. Returns up to 2048 characters. |
| `act` | `action`, target, `revision` and action arguments below. |
| `act_sequence` | One target and `revision`, 1–64 input objects in `actions`, optional final feedback. |
| `act_script` | Off by default. A short JavaScript program with loops and conditions. See [Scripts](#scripts). |
| `task` | Check a batch by `task_id`. Operations include `status`, `wait`, `pause`, `resume` and `cancel`. Set `image: true` for a progress frame. |
| `release` | `window` restores its original position. Add matching `pid` and `primary: true` to hand it to the user. |
| `finish` | Return all managed windows and close the work screen. The driver remains installed. |

`act` accepts one operation. Use physical pixels relative to the original image. If your client scales images, convert back with the reported width and height, or let LiteCUA do it with `max_side` or `units` below. A display image has its own revision and coordinate origin. Its `windows` list includes related popups in front-to-back order. For a dialog on another monitor, bind it separately and use its own revision. Recheck the parent when the dialog closes.

| Action | Arguments |
| --- | --- |
| `select` | `display: "virtual"` and `x, y` over a visible managed window. Selects it without clicking. |
| `click` | `x, y` and a window or display. Optional `via: "pen"` for a work-screen tap. |
| `right_click`, `middle_click`, `double_click` | Window or work display and `x, y`. Posted to the visible control. |
| `scroll` | `x, y, steps` and a window or display. ±1 to ±50 notches. Negative scrolls down. |
| `drag` | Window or work display and an SVG `path` in captured pixels. Each M starts a separate drag. L connects points. Empty subpaths do nothing. Each nonempty subpath counts toward the 64-action limit. On interruption, check `completed_subpaths` and `failed_subpath_attempted`. Omit `via` for automatic routing. |
| `cursor` | `window, x, y` places a click-through visual pointer in independent mode. It fades when idle and disappears on pause, release or a layout change. |
| `hover` | `x, y` posts a movement to the visible control. Some applications show hover content only for a physical pointer. |
| `key` | `window, key`. Enter, Tab, Backspace, Delete, Insert, Escape, Space, Home, End, PageUp, PageDown, arrows, F1–F12, a letter, digit or unshifted symbol, optionally with Ctrl, Alt or Shift. `recipient_closed: true` means the key was delivered and its window or page closed. Win combinations need `via: "foreground"`. |
| `paste` | One of `text`, `image` (absolute path) or `files` (absolute paths). Borrows the clipboard, presses Ctrl+V in the clicked field and puts the previous content back. `paste_not_read` means the application did not read it. |
| `type` | `window, field, text` for one empty, writable field, up to 1024 characters on one line. In a clicked native edit, text whose whole content is selected is replaced. Optional `via: "uia"`. Explicit `via: "message"` posts characters to the target without a field. |
| `invoke` | `window, field` for an inspected button. |
| `toggle` | `field` and desired `value` of `"on"` or `"off"`. Reads back state after at most one toggle. |
| `choose`, `expand`, `collapse` | An inspected field offering the requested action. |
| `range`, `scroll_to` | `field` and a numeric string in `value`. Use the reported range or a vertical percentage from 0 to 100. |
| `fill` | `entries` contains one to eight distinct `{"field":1,"text":"Ada"}` items from a single inspection. Requires empty, writable fields. |

### Smaller images and other coordinates

Set `max_side` (CLI `--max-side`, 200–8192) on `capture`, `use_window`, `inspect`, `act`, `act_sequence` or `task` to shrink the returned image. For example, 1280 limits the longer side to 1280 pixels. Each revision remembers its own scale. Send coordinates of the image you received and LiteCUA converts them. `width`, `height`, `image_region`, field and tree bounds, and the `client` rows of a work-screen capture use the same scale. `source_width` and `source_height` give the original size. `target` and `appeared_windows` keep physical pixels. Without `max_side` the image has its original size.

Over MCP, a large image comes as a JPEG with slight loss when that is clearly smaller. Smaller images stay lossless PNG. Size and coordinates are the same either way, so this saves transfer, not image tokens. Set `quality` (30–100, default 90) on the same tools to change it. 100 always returns a lossless PNG, for example when small text is unclear. The command line and the Hermes Lite engine default to 100. With `--output`, the file extension selects the format: `.png` is lossless and `.jpg` uses `--quality` or 90. Raw JSON has the image in `png` or `jpeg`.

Set `units: "normalized"` on `act` or `act_sequence` when a model gives coordinates from 0 to 1000. They always span the whole window or display, even if the image was cropped.

A revision detects moved or resized windows, not a page that scrolled inside one. Set `verify_view: true` (CLI `--verify-view`) on an input to compare the area around each point with the image of that revision. If it differs, the call returns `view_changed` and sends nothing. Add `after: "auto"` to receive the new image in the same call. It needs the revision of the latest image. Animated content can also trigger it.

Set `skip_unchanged: true` (CLI `--skip-unchanged`) on `capture`, `use_window`, `act` or `act_sequence` to save image tokens while nothing changes. If the new image is identical to the last whole image you received for the same target and size, the result has `image_omitted: true`, `frame_unchanged: true` and a usable revision, but no image. Leave it out when that image is no longer in your context.

### Explicit foreground input

For in-place windows, `start --pointer independent` returns the Windows pointer after foreground clicks, scrolls and drags when it still belongs to the gesture. Hover returns after a short dwell. Moving the mouse takes priority. `start --pointer shared` leaves the mouse at the endpoint. The `pointer_recovery` field reports the outcome. Background controls never move the Windows mouse to imitate a click. The work display keeps independent feedback in the preview.

With `via: "foreground"`, a focused in-place window accepts system input for `hover`, `click`, `double_click`, `right_click`, `scroll`, `drag`, `type` and `key`. These actions can move the physical mouse or type into the active editor. Use them only when foreground control is intended. Key combinations use Ctrl, Shift or Alt plus a letter, digit, navigation key or F1–F12. The engine checks the target and focus before dispatch. An interrupted input may have partial effects. There is no automatic escalation or window activation.

### Run a sequence

Call `act_sequence` over MCP. For the CLI, add `"command":"sequence"` and the active `"session"` to the object. Pipe it to `LiteCUA.exe request` or save it as a local UTF-8 file and use `LiteCUA.exe request --file task.json` or `LiteCUA.exe request task.json`. Use `LiteCUA.exe help request` for an example.

### Background execution

Set `background: true` to return a `task_id` once the sequence passes validation. Keep the same session open. Check `state`, `completed` and `total` while it runs. A terminal state of `completed`, `failed` or `cancelled` includes `result`. A successful status request alone does not establish that the actions succeeded.

```powershell
LiteCUA.exe task --session demo --task-id ID --operation wait --wait-ms 5000 --image
```

The wait budget defaults to 5 seconds and is capped at 15 seconds per call. Other requests can inspect, pause or cancel the batch while a caller waits. A pause takes effect at a gesture boundary. Use `cancel` to abandon remaining input while keeping the workspace. Check the outcome of any action already attempted. Use a new capture and revision to submit revised actions. The current task and up to eight previous background results are available within the session. Older results omit the final frame and revision.

During input, `capture` can return a live `preview_only` image. This preserves the current action's revision. After completion, use a new capture or the final result's revision for input. Set `notify_on_complete: true` on a background sequence to receive an MCP `notifications/message` at info level in clients supporting logging.

```json
{"window":123456,"revision":"FROM_CAPTURE","actions":[
  {"action":"click","x":86,"y":42},
  {"action":"key","key":"Tab"},
  {"action":"scroll","x":320,"y":250,"steps":-2}
],"after":"auto"}
```

Each step takes the arguments of an input action. Set the target, revision and feedback once. A step can include `delay_ms` from 0 to 5000 before execution. To press one key many times, set `repeat` from 1 to 500 on a single `key` action instead of repeating the step. A sequence holds at most 64 steps. Window fields refer to the original inspection. On the display, text and keys still require a valid clicked recipient. Each drag presses and releases independently. The request must fit in 128 KiB including JSON framing.

### Steps that wait for a control

In a window sequence, a step can name its control instead of giving a field or coordinates. LiteCUA looks it up when the step runs, so the control may appear, move or become enabled during the batch.

```json
{"window":123456,"revision":"FROM_CAPTURE","actions":[
  {"action":"click","label":"Report menu"},
  {"action":"invoke","label":"Archive","role":"Button"},
  {"action":"wait","label":"Working","gone":true},
  {"action":"invoke","label":"Confirm","wait_ms":5000}
],"after":"auto"}
```

| Step argument | Meaning |
| --- | --- |
| `label` | The exact accessible name. Menu entries match with or without their shortcut. |
| `role` | Optional role, such as `Button`, `Edit` or `Hyperlink`, when several controls share a name. |
| `wait_ms` | How long to wait for exactly one enabled match, 0–10000, default 3000. |
| `gone` | With `"action":"wait"`, wait until the name is no longer shown. |

`label` works with `wait`, `click`, `middle_click`, `right_click`, `double_click`, `hover`, `type`, `invoke`, `toggle`, `choose`, `expand`, `collapse`, `range` and `scroll_to`. Menus that open during the batch are searched too. Dialogs are not: a dialog stops the batch with `windows_changed`, so bind it with `use_window` and continue there. A `wait` step without a label only applies its `delay_ms`.

Nothing is sent for a step that ends with `label_not_found`, `label_ambiguous`, `label_disabled` or `label_uncertain`. `candidates` lists what was found. `label_uncertain` means the window has too many controls to rule out a second match.

### Results of a sequence

Check `completed` and each step's `effect`. A posted event remains unverified. With `after`, `frame_unchanged: true` means the image is identical to the one the action was based on. A changed window stack, stale layout, rejected action or unknown effect stops further input. `failed_step` starts at 1 and `failed_step_attempted` flags a potentially delivered step. Inspect the result before sending only the remaining actions. No previous action is rolled back. Use separate calls for decisions that depend on changing content inside an otherwise unchanged window.

For forms, prefer `inspect` and `fill`. A window sequence can also target an empty native Windows edit with a click immediately followed by `type` without a field. LiteCUA rechecks the clicked control, inserts the text and reads it back. An occupied field stops the sequence. Custom editors may require a different route. Check the actual recipient and contents after unverified input.

When a window change interrupts a sequence, `appeared_windows` describes the new windows at interruption. If you requested feedback, prefer `wait.appeared_windows` for the latest IDs, PIDs, owners and attachment status at the end of the wait. The revision in a returned frame still refers to its original target. Use `use_window` (CLI `attach` or `move`) for a new dialog. Request titles separately with `windows` if needed.

Over MCP, a failed `act`, `act_sequence` or finished `task` also has `next`, which says whether the step may be sent again.

### Scripts

`act_script` is for steps that depend on what the window shows, such as ticking every row over an amount. It is off by default and then does not appear in the tool list. Turn it on with `LiteCUA.exe scripts on`, or for one client by adding `--scripts` after `mcp` in its settings, then restart the client. `LiteCUA.exe scripts off` removes it again.

```json
{"window":123456,"revision":"FROM_CAPTURE","after":"auto",
 "code":"for (const r of find(/^Invoice/, 'CheckBox')) if (Number(r.label.split(' ').pop()) > 100 && r.state.value === 'off') click(r); return find(/^Total/)[0]?.label"}
```

| Function | Meaning |
| --- | --- |
| `find(name, role)` | Visible controls as `{label, role, enabled, bounds, center, actions, state}`. `name` is an exact name or a regular expression. The list has `truncated: true` if it may be incomplete. |
| `click`, `doubleClick`, `rightClick`, `hover` | `(name, role, ms)`, a row from `find`, or `(x, y)`. |
| `press(name, role, ms)`, `fill(name, text)` | Invoke a button or link. Fill an empty field. |
| `type(text)`, `key(key, repeat)` | Input for the clicked field. |
| `drag(path)`, `scroll(x, y, steps)` | As in `act`. |
| `wait(name, {role, ms, gone})`, `sleep(ms)` | Wait for a control, or up to 5 seconds. |
| `read(name, role)` | The text of one field. |
| `act({action, ...})` | Any step of a sequence. |
| `print(...)`, `return` | Text and a value for the result, up to 8 KB each. |

Coordinates refer to the image of `revision`, also when it was shrunk with `max_side`. In the script call, `max_side` only sizes the image returned with `after`. With `units: "normalized"`, points and the rows of `find` run from 0 to 1000.

Calls are synchronous and throw an error with `code` when they fail. Every input goes through the same checks as a single action. After an input whose effect is unknown, no further input is accepted, even if the script catches the error. At the time limit or on cancellation, a script that catches the error and goes on is ended. A script can send 200 inputs and run for `timeout_ms` (1000–55000, default 30000), with at most 2 seconds of computation between calls. The interpreter is a separate process without file, network or module functions. It is not an operating system sandbox. Inputs already sent are not undone when a script fails.

### Return an image with an action

```json
{"action":"click","window":123456,"revision":"FROM_CAPTURE","x":220,"y":86,"after":"auto"}
```

Include `after` on input actions or `capture`. With MCP, the result includes one image when available. Read the full coordinate space from `frame` and use the new top-level `revision`. Without `after`, action calls return their usual metadata only. For a local script, append `--after auto --output C:\Temp\result.png` with a fresh file name. Omit output on input commands when only the metadata is needed.

| Condition | Behavior |
| --- | --- |
| `auto`, `stable` | Compare successive frames until pixels stay stable for at least 110 ms. |
| `changed` | Compare with a frame taken before input, or at the start of a capture wait. |
| `window_appeared`, `window_closed` | Watch for a new visible top-level window in the same process, or a dialog of another process that blocks the target, such as a browser file picker. Bind it with the `pid` and `window` in `wait.appeared_windows`. `window_closed` watches for closure of the bound target. |
| `element_appeared`, `element_enabled`, `element_disappeared` | Look for an exact accessible name in `label` in the target window. |

The wait budget is `timeout_ms` (CLI `--timeout-ms`), 100–5000 ms, default 1500. Input delivery, the final capture and provider timeouts can add time. `wait.matched` describes the condition, `effect` describes the input. A timeout returns the latest available state. If the target is blocked or gone, check `wait.appeared`, `frame_unavailable` or `observation_error` before continuing. A failed observation never retries input.

If the accessibility provider stops responding, `wait.error` records the failure and a separate process attempts a pixel capture. A failed input can also return an image. Check the action status even when an image is present.

Use `crop: true` (CLI `--crop`) for a known layout. The returned image covers the changed tiles with padding when that region is smaller than half the frame. Otherwise it covers the whole image. Add `image_region.x` and `.y` to local PNG coordinates before acting. Comparison runs only during the request, for targets up to 12 megapixels.

Form filling checks the whole set before writing, then validates the target and reads back each field. An interruption leaves completed fields in place. Inspect again before continuing. Submit or send in a separate call.

For `type` and `key` on the work display, click the intended control first. Confirm the editor visually, then use the new display revision with `pointer.keyboard` set. Use window revisions for field IDs. Window messages may be ignored.

### Example

After `start` and `use_window`, translate the model's decision into one tool call. Replace both identifiers with current values.

```json
{
  "action": "drag",
  "window": 123456,
  "revision": "revision-from-use-window",
  "path": "M 40 180 Q 140 90 240 180"
}
```

### Automatic input selection

Leave `via` unset to let LiteCUA choose a control pattern, window messages or independent touch. A coordinate click can use a single matching button or toggle from an inspection. Native controls can also be recognized on demand. A draft inserted into a standard edit control is read back. The current task can reuse verified field metadata after rechecking the control, its location and its state. `status.routing` reports verification, reuse and avoidance counts. Pausing or returning all windows clears the remembered choices.

`target_unavailable` means that a window or control could not take input. Its `reason` is `disabled`, `hidden`, `minimized`, `closed`, `hung` or `state_unreadable`, and `unavailable_window` names the window. A disabled window usually has a dialog open, so check `windows`. An action may report `selected_by` or `fallback_from`. Automatic fallback is limited to failures known to precede delivery. No action escalates to foreground input or pen automatically. Some apps, such as Excel when selecting cells or Tk controls, ignore background drags or clicks. On the work screen, repeat that step with an explicit `via: "pen"`. It does not take the keyboard focus, but it borrows the system pointer for a moment and then puts it back. A non-null `pointer_recovery` reports the outcome after pen-up. Check the image before sending another stroke.

Pointer paths must stay on the same control. LiteCUA checks the path before pressing, then checks again as it moves. `input.captured` counts samples where the control held mouse capture. `capture_busy` means a previous press is still active. `capture_changed` or `capture_still_held` can follow partial delivery. Inspect the target and check `failed_step_attempted` before continuing. The engine never releases another application's capture.

Explicit foreground input can return `input_busy` when physical buttons or modifiers are down. A changed or covered edit control requires a fresh inspection or click. Escape, and Tab or Enter in a native control, invalidate the previous keyboard target. Web pages and canvases keep it after Tab and Enter.

Windows that draw a composition surface, such as UWP and WinUI apps, ignore posted input. In place, a click uses the accessible control at that point, and other pointer input returns `surface_unsupported`. UWP apps also refuse background keys and scrolling. Use `inspect` and field actions, or the work screen for pointer input.

An error with `revision_valid: true` sent nothing, and the same revision can be used again.

### Precision touchpads

Run `LiteCUA.exe pad-info` to check support. The `pad_assist` field in `status` indicates availability. Touchpad assistance can supply missing cursor movement, left clicks, physical drags and vertical scrolling during work-screen touch input. Native mouse activity cancels pending assistance. Some apps ignore posted messages. Earlier Windows builds rely on the touchpad status exposed by Windows.

If Windows reports a physical left press but stops moving the primary cursor, LiteCUA can supply the missing motion. If both the button and movement are missing, sustained one-finger travel on a pressed clickpad can initiate a drag on the foreground window's client area or draggable title bar. Changing the target before the drag cancels the pending press.

The CLI option `--motion-stats` on a work-screen drag adds sampling before and after the stroke. During the initial interval, move one finger normally to calibrate cursor speed. Samples mixed with external mouse activity are excluded. Calibration stays inside the current worker. Add `--gesture-panel` on a long diagnostic drag to exercise independent touch and confine compensation to the panel. Use a blank touch-capable test canvas. Follow the panel prompts to tap, press and scroll. The `input.motion` and `input.touchpad` summaries contain aggregate measurements only.

After input take another image. An `unverified` result means that the event was delivered without confirming the app's visible state. An `unknown` effect or a timeout may follow a successful action. Look before retrying. For a popup, capture the work screen and find the dialog's own handle. The user can pause or take back control. Respect a user stop.

### Lifecycle

Call `finish` at task end even if work failed. Each MCP host can keep its stdio process alive between prompts. The desktop controller also observes cancellation, pipe closure and the MCP process lifetime. A host which keeps a server alive and sends no finish or cancel gives no reliable turn boundary. Pressing Esc twice or the Stop button remains available. A single Esc goes to the user's own app. After a user stop, calls return `stopped_by_user`. Call `start` again only when the user asks to continue. If the engine process dies, the next `start` or `finish` returns the windows it left on the work screen. A user takeover or an application opening a modal dialog can interrupt input. A virtual display is part of the same desktop, not a security boundary.

## CLI

Use `--session` on each command. A private label prevents accidental collisions. The named pipe is scoped to the current Windows user. `--owner-pid` binds the task to a long-lived script or process. If using a terminal directly, always run `stop`. Use the following on a single open Paint window to capture the client without editing the drawing.

```powershell
# LiteCUA prints UTF-8, which some consoles do not expect.
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$exe = (Resolve-Path .\LiteCUA.exe).Path
$session = [guid]::NewGuid().ToString('N')
function Invoke-LiteCua {
    $json = & $exe @args --session $session
    if ($LASTEXITCODE) { throw $json }
    $json | ConvertFrom-Json
}
$apps = @( (Invoke-LiteCua windows --app mspaint).windows )
if ($apps.Count -ne 1) { throw 'Open exactly one Paint window for this example.' }
$target = $apps[0]
$null = Invoke-LiteCua start --virtual --owner-pid $PID
try {
    $null = Invoke-LiteCua move --pid $target.pid --window $target.window --display virtual --fit
    $png = Join-Path $env:TEMP "$session.png"
    Invoke-LiteCua capture --window $target.window --output $png
} finally {
    Invoke-LiteCua stop
}
```

CLI `start` alone opens window mode. Use `attach --window HWND --pid PID` in place. `observe --window HWND` supplies fresh geometry and a revision without taking an image. Input verbs are top-level CLI commands. For example, `scroll --window HWND --revision REV --x 120 --y 180 --steps -2`. Use `--inline` instead of `--output` to receive an in-memory PNG as base64 alongside `observation`. For a file, supply a new absolute local .png path.

`LiteCUA.exe request` also accepts a single JSON object on stdin. The keys are `command`, `session` and the corresponding options without the leading dashes. The CLI returns JSON and exits nonzero on failure. Keep revisions tied to their original window or display. Never log sensitive screenshots or text by default.
