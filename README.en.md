<p align="center"><img src="assets/litecua.png" width="76" alt=""></p>
<h1 align="center">LiteCUA</h1>
<p align="center">Windows desktop automation for MCP clients, command-line tools and Agent Skills</p>
<p align="center">
  <a href="https://github.com/hejuntt1014/LiteCUA/releases">Download for Windows x64</a> ·
  <a href="docs/agent-setup.md">For AI agents</a> ·
  <a href="docs/API.md">API</a> ·
  <a href="README.md">简体中文</a>
</p>

LiteCUA lets Codex, Claude Code, OpenCode and DeepSeek Harness work with Windows apps you already have open. For example, an agent can compare a spreadsheet with orders in a signed-in browser on a virtual monitor while you keep working on your main screen. Windows return to their original positions when the task ends.

Runs on Windows 10 and 11 x64. The standalone executable uses your client's model. No separate gateway or API key is required.

## Installation

**Windows app** — Download `LiteCUA.exe` from [Releases](https://github.com/hejuntt1014/LiteCUA/releases), open it and choose **Connect** next to your client. Select **Install driver** to use a virtual monitor. LiteCUA can reuse an existing compatible driver.

**PowerShell** — Install for Codex in your Windows user account. Replace `codex` with `claude`, `opencode` or `dsh` for another client, or use `detected` for all detected clients.

```powershell
$url = 'https://raw.githubusercontent.com/hejuntt1014/LiteCUA/main/install.ps1'
Invoke-WebRequest $url -OutFile .\install.ps1 -UseBasicParsing
.\install.ps1 -Client codex
```

The [installer](install.ps1) downloads and verifies the newest Windows release, including previews. Add `-DryRun` to inspect the changes or `-InstallDriver` to set up the virtual monitor. Driver installation requires administrator privileges and can briefly interrupt the display.

<details>
<summary><strong>Setup window</strong></summary>

<p align="center"><img src="assets/setup.en.png" width="570" alt="Setup window"></p>

The app follows the Windows display language. Use `.\LiteCUA.exe setup --lang en` or `.\LiteCUA.exe setup --lang zh` to override it for one launch.

</details>

<details>
<summary><strong>Install from a local executable</strong></summary>

```powershell
.\LiteCUA.exe clients
.\LiteCUA.exe install detected --dry-run
.\LiteCUA.exe install codex
.\LiteCUA.exe doctor
```

`clients` lists the configuration and skill paths for each client. You can use windows in place without installing the display driver.

</details>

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
<summary><strong>Configure another MCP client</strong></summary>

Use a local stdio connection and the absolute path to your copy of LiteCUA.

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

## First task

Restart the client. Open a new chat with a model that supports images and tools. Start Windows Paint with a blank canvas and try this request.

> Use LiteCUA to move Paint to the work screen and draw a circle. Check it with a screenshot and bring the window back. Leave the canvas open and unsaved.

Drag, resize or minimize the preview in the upper right. If you need to sign in, the agent can return just that window. Press **Esc** or click **Stop** to end control.

Use [`act_sequence`](docs/API.md#run-a-sequence) for predictable steps and [return one screenshot](docs/API.md#return-an-image-with-an-action) at the end. When the next step depends on the result, wait for a specific window or control. Use `inspect` to match controls to their positions in the same image.

## For AI agents

Paste this request into your client.

```text
Read https://github.com/hejuntt1014/LiteCUA/blob/main/docs/agent-setup.md
Install LiteCUA for this client on my Windows PC. Verify the MCP connection and the skill file.
```

## Update and remove

Run `.\LiteCUA.exe update all` from a newer download to update connected clients. Run `.\LiteCUA.exe uninstall codex` to remove one connection. Shared skills stay until the last client disconnects. You can remove the display driver separately in setup.

## Desktop access

- During work-screen touch input, LiteCUA can compensate for missed movement, clicks, physical drags and vertical scrolling on compatible [precision touchpads](docs/API.md#precision-touchpads).
- Both monitors share one Windows sign-in, keyboard focus and clipboard. Apps can activate themselves or ignore background input.
- The preview stays local. Your client may send requested images, window titles and control text to the model provider. A work-screen image may include other windows.
- One task controls each unlocked interactive desktop. Some elevated windows, protected content and remote desktop setups are unsupported.

[API reference](docs/API.md) · [Build from source](docs/BUILD.md) · [Hermes Desktop Lite](https://github.com/hejuntt1014/hermes-desktop-lite) · [MIT](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
