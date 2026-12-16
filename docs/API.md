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

Use one active workspace per interactive desktop. `workspace_busy` means another session owns the desktop. After it finishes, start your session and observe again before sending input. `worker_busy` means the engine could not accept the request while processing another command. Check its status when the command finishes. MCP sessions are assigned by the server. The work screen opens on `start`, not on connecting or discovering tools.

| Tool | Arguments and behavior |
| --- | --- |
| `status` | Read the current session, capabilities and display state. |
| `windows` | Filter by optional `app` (executable name). Check `display`, `enabled` and `owner_window` when matching a dialog. Set `titles: true` only when needed. |
| `start` | Defaults to `mode: "work"`. Use `mode: "window"` to start in place. Optional `pointer` is `"independent"` (default) or `"shared"` for in-place windows. Repeating start preserves bindings. |
| `use_window` | Use `pid` and `window` from one row. Mix `placement: "work"` and `placement: "here"` in one session. The former opens the work display as needed and accepts `fit: true`. The latter leaves the window wherever it is. Recapture if `viewport_changing` is true. |
| `capture` | Choose `window` or `display: "virtual"`. The response contains text metadata and an inline PNG. |
| `observe` | Fresh geometry and a revision for `window` or `display: "virtual"` without pixels. Use in a verified batch and recapture to check results. |
| `inspect` | `window` and optional `labels: true`. Add `image: true` (CLI `--output ABSOLUTE_NEW.png`) for field IDs, actions, state and a PNG sharing one revision. `tree: true` (CLI `--tree`) adds the control hierarchy including static labels. Check `tree.truncated` at the 512-node or 40-level limit. Use the linked field ID for input. |
| `read` | `window, revision, field` from inspection. For a visible grid cell supply zero-based `row, column`. Returns up to 2048 characters. |
| `act` | `action`, target, `revision` and action arguments below. |
| `act_sequence` | One target and `revision`, 1–64 input objects in `actions`, optional final feedback. |
| `task` | Check a batch by `task_id`. Operations include `status`, `wait`, `pause`, `resume` and `cancel`. Set `image: true` for a progress frame. |
| `release` | `window` restores its original position. Add matching `pid` and `primary: true` to hand it to the user. |
| `finish` | Return all managed windows and close the work screen. The driver remains installed. |

`act` accepts one operation. Use physical pixels relative to the original image. If your client scales images, convert back with the reported width and height. A display image has its own revision and coordinate origin. Its `windows` list includes related popups in front-to-back order. For a dialog on another monitor, bind it separately and use its own revision. Recheck the parent when the dialog closes.

| Action | Arguments |
| --- | --- |
| `select` | `display: "virtual"` and `x, y` over a visible managed window. Selects it without clicking. |
| `click` | `x, y` and a window or display. Optional `via: "pen"` for a work-screen tap. |
| `right_click`, `double_click` | Window or work display and `x, y`. Posted to the visible control. |
| `scroll` | `x, y, steps` and a window or display. ±1 to ±10 notches. Negative scrolls down. |
| `drag` | Window or work display and an SVG `path` in captured pixels. Each M starts a separate drag. L connects points. Empty subpaths do nothing. Each nonempty subpath counts toward the 64-action limit. On interruption, check `completed_subpaths` and `failed_subpath_attempted`. Omit `via` for automatic routing. |
| `cursor` | `window, x, y` places a click-through visual pointer in independent mode. It fades when idle and disappears on pause, release or a layout change. |
| `hover` | `x, y` posts a movement to the visible control. Some applications show hover content only for a physical pointer. |
| `key` | `window, key`. Enter, Tab, Backspace, Delete, Escape, Space, Home, End, PageUp, PageDown, Left, Right, Up, Down or F1–F12. No global keyboard shortcuts. |
| `type` | `window, field, text` for one empty, writable field, up to 1024 characters on one line. Optional `via: "uia"`. Explicit `via: "message"` posts characters to the target without a field. |
| `invoke` | `window, field` for an inspected button. |
| `toggle` | `field` and desired `value` of `"on"` or `"off"`. Reads back state after at most one toggle. |
| `choose`, `expand`, `collapse` | An inspected field offering the requested action. |
| `range`, `scroll_to` | `field` and a numeric string in `value`. Use the reported range or a vertical percentage from 0 to 100. |
| `fill` | `entries` contains one to eight distinct `{"field":1,"text":"Ada"}` items from a single inspection. Requires empty, writable fields. |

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

Each step takes the arguments of an input action. Set the target, revision and feedback once. A step can include `delay_ms` from 0 to 5000 before execution. Window fields refer to the original inspection. On the display, text and keys still require a valid clicked recipient. Each drag presses and releases independently. The request must fit in 128 KiB including JSON framing.

Check `completed` and each step's `effect`. A posted event remains unverified. A changed window stack, stale layout, rejected action or unknown effect stops further input. `failed_step` starts at 1 and `failed_step_attempted` flags a potentially delivered step. Inspect the result before sending only the remaining actions. No previous action is rolled back. Use separate calls for decisions that depend on changing content inside an otherwise unchanged window.

For forms, prefer `inspect` and `fill`. A window sequence can also target an empty native Windows edit with a click immediately followed by `type` without a field. LiteCUA rechecks the clicked control, inserts the text and reads it back. An occupied field stops the sequence. Custom editors may require a different route. Check the actual recipient and contents after unverified input.

When a window change interrupts a sequence, `appeared_windows` describes the new windows at interruption. If you requested feedback, prefer `wait.appeared_windows` for the latest IDs, PIDs, owners and attachment status at the end of the wait. The revision in a returned frame still refers to its original target. Use `use_window` (CLI `attach` or `move`) for a new dialog. Request titles separately with `windows` if needed.

### Return an image with an action

```json
{"action":"click","window":123456,"revision":"FROM_CAPTURE","x":220,"y":86,"after":"auto"}
```

Include `after` on input actions or `capture`. With MCP, the result includes one PNG when available. Read the full coordinate space from `frame` and use the new top-level `revision`. Without `after`, action calls return their usual metadata only. For a local script, append `--after auto --output C:\Temp\result.png` with a fresh file name. Omit output on input commands when only the metadata is needed.

| Condition | Behavior |
| --- | --- |
| `auto`, `stable` | Compare successive frames until pixels stay stable for at least 110 ms. |
| `changed` | Compare with a frame taken before input, or at the start of a capture wait. |
| `window_appeared`, `window_closed` | Watch for a new visible top-level window in the same process or closure of the bound target. |
| `element_appeared`, `element_enabled` | Look for an exact accessible name in `label` in the target window. |

The wait budget is `timeout_ms` (CLI `--timeout-ms`), 100–5000 ms, default 1500. Input delivery, the final capture and provider timeouts can add time. `wait.matched` describes the condition, `effect` describes the input. A timeout returns the latest available state. If the target is blocked or gone, check `wait.appeared`, `frame_unavailable` or `observation_error` before continuing. A failed observation never retries input.

If the accessibility provider stops responding, `wait.error` records the failure and a separate process attempts a pixel capture. A failed input can also return an image. Check the action status even when an image is present.

Use `crop: true` (CLI `--crop`) for a known layout. The returned PNG covers the changed tiles with padding when that region is smaller than half the frame. Otherwise it covers the whole image. Add `image_region.x` and `.y` to local PNG coordinates before acting. Comparison runs only during the request, for targets up to 12 megapixels.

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

An action may report `selected_by` or `fallback_from`. Automatic fallback is limited to failures known to precede delivery. No action escalates to foreground input or pen automatically. Explicit `via: "pen"` can move the system pointer. A non-null `pointer_recovery` reports the outcome after pen-up. Check the image before sending another stroke.

Pointer paths must stay on the same control. LiteCUA checks the path before pressing, then checks again as it moves. `input.captured` counts samples where the control held mouse capture. `capture_busy` means a previous press is still active. `capture_changed` or `capture_still_held` can follow partial delivery. Inspect the target and check `failed_step_attempted` before continuing. The engine never releases another application's capture.

Explicit foreground input can return `input_busy` when physical buttons or modifiers are down. A changed or covered edit control requires a fresh inspection or click. Tab, Enter and Escape invalidate the previous keyboard target.

### Precision touchpads

Run `LiteCUA.exe pad-info` to check support. The `pad_assist` field in `status` indicates availability. Touchpad assistance can supply missing cursor movement, left clicks, physical drags and vertical scrolling during work-screen touch input. Native mouse activity cancels pending assistance. Some apps ignore posted messages. Earlier Windows builds rely on the touchpad status exposed by Windows.

If Windows reports a physical left press but stops moving the primary cursor, LiteCUA can supply the missing motion. If both the button and movement are missing, sustained one-finger travel on a pressed clickpad can initiate a drag on the foreground window's client area or draggable title bar. Changing the target before the drag cancels the pending press.

The CLI option `--motion-stats` on a work-screen drag adds sampling before and after the stroke. During the initial interval, move one finger normally to calibrate cursor speed. Samples mixed with external mouse activity are excluded. Calibration stays inside the current worker. Add `--gesture-panel` on a long diagnostic drag to exercise independent touch and confine compensation to the panel. Use a blank touch-capable test canvas. Follow the panel prompts to tap, press and scroll. The `input.motion` and `input.touchpad` summaries contain aggregate measurements only.

After input take another image. An `unverified` result means that the event was delivered without confirming the app's visible state. An `unknown` effect or a timeout may follow a successful action. Look before retrying. For a popup, capture the work screen and find the dialog's own handle. The user can pause or take back control. Respect a user stop.

### Lifecycle

Call `finish` at task end even if work failed. Each MCP host can keep its stdio process alive between prompts. The desktop controller also observes cancellation, pipe closure and the MCP process lifetime. A host which keeps a server alive and sends no finish or cancel gives no reliable turn boundary. Esc or the Stop button remains available. A user takeover or an application opening a modal dialog can interrupt input. A virtual display is part of the same desktop, not a security boundary.

## CLI

Use `--session` on each command. A private label prevents accidental collisions. The named pipe is scoped to the current Windows user. `--owner-pid` binds the task to a long-lived script or process. If using a terminal directly, always run `stop`. Use the following on a single open Paint window to capture the client without editing the drawing.

```powershell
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
