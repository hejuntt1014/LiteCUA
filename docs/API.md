# LiteCUA from an agent or script

Run the Windows executable on the logged-in computer. Local clients launch `LiteCUA.exe mcp` over stdin and stdout. No web server, API key, Python or Node.js runtime is needed for normal use. The [skill](../skills/litecua/SKILL.md) gives the agent an operating procedure.

## Setup commands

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

Use one active workspace per interactive desktop. A second controller receives `workspace_busy`. MCP sessions are assigned by the server. The work screen opens on `start`, not on connecting or discovering tools.

| Tool | Arguments and behavior |
| --- | --- |
| `status` | Read the current session, capabilities and display state. |
| `windows` | Filter by optional `app` (executable name). Set `titles: true` only when needed. |
| `start` | `mode: "work"` by default. `mode: "window"` explicitly allows in-place control without a virtual display. |
| `use_window` | `pid` and `window` from the same row. In work mode, `fit: true` fills the available area without OS maximization. Returns an image. |
| `capture` | Choose `window` or `display: "virtual"`. The response contains text metadata and an inline PNG. |
| `inspect` | `window` and optional `labels: true`. Returns UI Automation button and editable field IDs. |
| `act` | `action`, target, `revision` and action arguments below. |
| `release` | `window` restores its original position. Add matching `pid` and `primary: true` to hand it to the user. |
| `finish` | Return all managed windows and close the work screen. The driver remains installed. |

`act` accepts a single operation. Use physical pixels relative to the original image. If your client scales images, convert back with the reported width and height. A display image has its own revision and coordinate origin. Its `windows` list is ordered front to back. Controls, text, ink and keys always require the window target.

| Action | Arguments |
| --- | --- |
| `select` | `display: "virtual"` and `x, y` over a visible managed window. Selects it without clicking. |
| `click` | `x, y` and a window or display. Optional `via: "pen"` for a work-screen tap. |
| `right_click`, `double_click` | `window` and `x, y`. Posted to the visible control. |
| `scroll` | `x, y, steps` and a window or display. ±1 to ±10 notches. Negative scrolls down. |
| `drag` | `window, path` with one SVG subpath, commands M/L/H/V/Q/C/Z and lowercase equivalents. `via: "pen"` for ink. |
| `cursor` | `window, x, y` moves an independent visual pointer. |
| `key` | `window, key`. Enter, Tab, Backspace, Delete, Escape, Space, Home, End, PageUp, PageDown, Left, Right, Up, Down or F1–F12. No global keyboard shortcuts. |
| `type` | `window, field, text` for one empty, writable field, up to 1024 characters on one line. Optional `via: "uia"`. Explicit `via: "message"` posts characters to the target without a field. |
| `invoke` | `window, field` for an inspected button. |

### Example

After `start` and `use_window`, translate the model's decision into one tool call. Replace both identifiers with current values.

```json
{
  "action": "drag",
  "window": 123456,
  "revision": "revision-from-use-window",
  "via": "pen",
  "path": "M 40 180 Q 140 90 240 180"
}
```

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
