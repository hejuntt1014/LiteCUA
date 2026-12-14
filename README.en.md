<div align="center">
  <img src="assets/litecua.png" width="90" alt="LiteCUA">
  <h1>LiteCUA</h1>
  <p><strong>Give your AI a work screen. Keep yours.</strong></p>
  <p>Windows 10 / 11 x64 · MCP · Agent Skill · CLI</p>
  <p><a href="https://github.com/hejuntt1014/LiteCUA/releases/download/v0.1.0-preview.1/LiteCUA.exe">Download LiteCUA.exe</a> · <a href="https://github.com/hejuntt1014/LiteCUA/releases">Releases</a> · <a href="README.md">简体中文</a></p>
</div>

Give a desktop agent a second Windows display. It can move an already-open app onto the work screen, inspect controls, draw or type, and return the window when finished. A floating preview stays on your main screen. Your existing client supplies the model. LiteCUA runs locally without a Hermes installation, gateway or additional API key.

## Quick start

1. Run [LiteCUA.exe](https://github.com/hejuntt1014/LiteCUA/releases/download/v0.1.0-preview.1/LiteCUA.exe). The Windows x64 executable includes the .NET desktop runtime. The preview app is unsigned. Compare its SHA-256 with [the published checksum](https://github.com/hejuntt1014/LiteCUA/releases/download/v0.1.0-preview.1/SHA256SUMS.txt).
2. Choose **Install driver**. Windows prompts for administrator access on installation and may briefly blink. Normal tasks run as the desktop user. The compatible driver installed by Hermes Lite is shared.
3. Choose **Connect** next to Codex, Claude Code, OpenCode or DeepSeek Harness. This adds a local MCP entry and an Agent Skill to your user settings. You can close setup.
4. Restart your client, use a vision model with tool support, and start a new chat. If prompted, review and enable the local `litecua` server.

Try this with a new blank canvas open in Paint.

> Use LiteCUA to move Paint to the work screen. Draw a sunrise over two hills, then return the window. Leave it open without saving.

Drag, resize or hide the preview while working. For a sign-in, ask the agent to return just the relevant window, then tell it when you're ready. **Esc** or the on-screen Stop button ends control. If another app has reserved Esc, use the button.

Agents call `finish` when done. LiteCUA also returns managed windows on disconnect or MCP server process exit. Some clients keep a connection alive across turns. If the model omits `finish`, use Stop. The driver stays installed.

## Other clients

Run `LiteCUA.exe mcp` as a local stdio server. A typical configuration is shown below.

```json
{
  "mcpServers": {
    "litecua": { "command": "C:/Tools/LiteCUA.exe", "args": ["mcp"] }
  }
}
```

[Skill](skills/litecua/SKILL.md) · [MCP tools, CLI, configuration and examples](docs/API.md) · [Build and test](docs/BUILD.md)

## Scope and privacy

The work display shares your login session, focus and clipboard. A dialog or application may still activate itself. Background input depends on the app. Use one controlling task at a time on an unlocked interactive desktop. Secure prompts, protected content, elevated apps and some remote desktop environments may be inaccessible.

The preview is local. Requested screenshots, titles and control labels go to the connected client and may reach its model provider. A work-screen capture can include other visible windows. Only connect trusted clients. Window mode can operate in place without installing the virtual display driver.

## License

The shared work-screen engine comes from [Hermes Desktop Lite](https://github.com/hejuntt1014/hermes-desktop-lite). Source is [MIT licensed](LICENSE). Thanks to [VirtualDrivers](https://github.com/VirtualDrivers/Virtual-Display-Driver) for the display driver and [Cua](https://github.com/trycua/cua) for the independent pointer. See [third-party notices](THIRD_PARTY_NOTICES.md).
