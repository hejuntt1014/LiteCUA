![LiteCUA · Windows computer use for AI agents](assets/litecua-banner.svg)

<p align="center">
  <a href="README.md">中文</a> ·
  <a href="https://github.com/hejuntt1014/LiteCUA/releases">Download</a> ·
  <a href="docs/agent-setup.md">Agent setup</a> ·
  <a href="docs/API.md">API</a> ·
  <a href="skills/litecua/SKILL.md">Skill</a>
</p>

**Give your agent a second screen. Keep your main screen for yourself.** LiteCUA moves the Windows apps you already have open to a virtual monitor. Keep writing on your main display, watch the agent in a live preview and take your windows back when you're ready.

![Switching themes and conversations in Hermes Lite while LiteCUA draws a cat against the sunset in LazPaint](assets/work-screen.webp)

[28-second demo](assets/litecua-showcase.mp4) · [Real-time recording (1:46)](assets/litecua-realtime.mp4) · [Full-size screenshot](assets/live-preview.png)

On the main screen, two [Hermes Lite](https://github.com/hejuntt1014/hermes-desktop-lite) chats are open. While you switch themes and draft a postcard, LiteCUA keeps drawing in LazPaint. Both windows were recorded together on the same Windows desktop.

Runs on **Windows 10 and 11 x64**. A single `LiteCUA.exe` connects to Codex, Claude Code, OpenCode and DeepSeek Harness. LiteCUA uses the model in your client. No separate gateway or API key is required.

A Linux and macOS preview lives in [`unix/`](unix/README.md) and is currently used inside Hermes Lite. Linux has been tested on a virtual X11 display. **macOS has only been compiled and has not yet been tested on a real Mac.**

## Choose which windows to share

- **Keep your session.** Move a signed-in browser and an open spreadsheet to the work screen to reconcile orders. You can also leave selected windows in place.
- **Take back one window.** If a site needs your sign-in or approval, ask the agent to return just that window. The others can stay on the work screen.
- **Stay in control.** Drag, resize or minimize the preview. Press **Esc** twice or click **Stop** to end control, restore the windows and release the virtual monitor.

![Hermes Lite with its conversation sidebar open and the finished sunset scene in the floating work-screen preview](assets/live-preview.png)

*The demo uses scripted input on both screens. LiteCUA draws the foreground, including the cat, railing and shooting star, over a prepared AI-generated sunset.*

## Quick start

1. Download `LiteCUA.exe` from [Releases](https://github.com/hejuntt1014/LiteCUA/releases), check its hash against the matching `SHA256SUMS.txt` and open it.
2. Click **Connect** next to your client. For a virtual monitor, click **Install driver**. LiteCUA can reuse a compatible driver. The first installation requires administrator privileges.
3. Restart the client. Start a chat with a model that supports images and tool calls. Open a blank canvas in LazPaint and try this prompt.

> Use LiteCUA to move LazPaint to the work screen. Draw the silhouette of a cat sitting on a railing, looking at a shooting star. Check the result with a screenshot, then return the window to my main display. Leave the canvas open and unsaved.

The [downloadable preview](https://github.com/hejuntt1014/LiteCUA/blob/v0.1.0-preview.1/README.en.md) is unsigned. The default build uses VirtualDrivers. The demo was recorded on Windows 11 with a [source build](docs/BUILD.md#litedisplay-lab-build) and the [LiteDisplay](https://github.com/hejuntt1014/LiteDisplay) test driver.

<details>
<summary><strong>GitHub CLI</strong></summary>

```powershell
$repo = 'hejuntt1014/LiteCUA'
$tag = gh release list -R $repo --exclude-drafts --limit 1 --json tagName --jq '.[0].tagName'
gh release download $tag -R $repo -p LiteCUA.exe -p SHA256SUMS.txt
Get-FileHash .\LiteCUA.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt
```

Compare the hashes, then run `.\LiteCUA.exe install codex`.

</details>

<details>
<summary><strong>Install with PowerShell</strong></summary>

```powershell
$url = 'https://raw.githubusercontent.com/hejuntt1014/LiteCUA/main/install.ps1'
Invoke-WebRequest $url -OutFile .\install.ps1 -UseBasicParsing
.\install.ps1 -Client codex
```

The [installer](install.ps1) downloads and verifies the newest release, including previews. Replace `codex` with `claude`, `opencode`, `dsh` or `detected`. Use `-DryRun` to preview configuration paths or `-InstallDriver` to install the display driver.

</details>

<details>
<summary><strong>Configure another MCP client</strong></summary>

Use a local stdio connection. Replace the path with the absolute path to your executable.

```json
{
  "mcpServers": {
    "litecua": {
      "command": "C:/Tools/LiteCUA.exe",
      "args": ["mcp"]
    }
  }
}
```

Clients with Agent Skills support can also load [SKILL.md](skills/litecua/SKILL.md).

</details>

<details>
<summary><strong>Connect from a local executable</strong></summary>

```powershell
.\LiteCUA.exe clients
.\LiteCUA.exe install detected --dry-run
.\LiteCUA.exe install codex
.\LiteCUA.exe doctor
```

`clients` lists each client’s configuration and skill paths. Using windows in place requires no virtual display driver.

</details>

## Developer interfaces

These interfaces describe the `main` branch. Use the local MCP server or the CLI.

| Task | LiteCUA interface |
| --- | --- |
| Select a window | Find an app with `windows`. Use `use_window` to move it or leave it in place. Both placements work in the same task. |
| Inspect the UI | Get an image, a control tree and field IDs together with `inspect`. Use `read` for a field or a visible spreadsheet cell. |
| Act | Use `act` to click, scroll, drag along a path or fill a form. Group predictable steps in one [`act_sequence`](docs/API.md#run-a-sequence), which can wait for a control by name. For loops and conditions, turn on [`act_script`](docs/API.md#scripts). |
| Check the result | Pass the latest `revision` with the next action. Observe again if the layout changes. [Wait for a control or a stable image](docs/API.md#return-an-image-with-an-action) before capturing the result. |
| Hand back control | Return one window with `release` or end the task and return all windows with `finish`. |

[CLI example](docs/API.md#cli) · [MCP tools](docs/API.md#mcp-tools) · [Precision touchpads](docs/API.md#precision-touchpads) · [Build from source](docs/BUILD.md) · [Hermes Desktop Lite](https://github.com/hejuntt1014/hermes-desktop-lite)

## Privacy and desktop access

- In-place control defaults to independent pointer mode. LiteCUA tries to restore the pointer after a foreground gesture. Moving the mouse yourself takes priority.

- Both displays share one Windows session, focus and clipboard. Apps can activate themselves. Explicit foreground and pen input can move the system pointer.
- The preview stays local. Your client may send requested screenshots, window titles and control text to the model provider. Full-screen captures can include other windows.
- Each unlocked interactive desktop supports one active task. Elevated windows, protected content and some remote desktop environments may be unavailable.

## Update and remove

Run `.\LiteCUA.exe update all` from a newer download to update connected clients. Run `.\LiteCUA.exe uninstall codex` to disconnect one client. Shared skills remain until the last client disconnects. Before removing the display driver in setup, check whether other applications still use it.

[MIT license](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
