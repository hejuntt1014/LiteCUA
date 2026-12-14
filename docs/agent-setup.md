# Install LiteCUA for a Windows client

Use the interactive Windows user's account. Identify the client from the current session. If the installation target is ambiguous, ask which client to connect. Do not read API keys or copy configuration between profiles.

| Client | Installer argument | Verify after restarting |
| --- | --- | --- |
| Codex | `codex` | `codex mcp list` |
| Claude Code | `claude` | `claude mcp list` |
| OpenCode | `opencode` | `opencode mcp list` |
| DeepSeek Harness | `dsh` | Check the local MCP tools in a new chat |

## Connect

Run the [PowerShell installer](../install.ps1) from the repository on the Windows PC. If you have a release executable, use the [local installation commands](API.md#setup-commands) instead. Replace `codex` with the chosen argument.

```powershell
.\install.ps1 -Client codex -DryRun
.\install.ps1 -Client codex
```

The installer uses the current account's client settings and registers a local stdio server. If it reports a manual registration or a customized skill, preserve the user's files and explain the conflict. Do not overwrite them.

## Verify

```powershell
$exe = Join-Path $env:LOCALAPPDATA 'LiteCUA\bin\LiteCUA.exe'
& $exe clients
& $exe doctor
```

Check the requested client's `installed` field, the skill file at the returned path, and the driver status. If the user requested a virtual monitor and the driver is missing, run `& $exe driver-install`. Windows may prompt the user for elevation. Window-only use needs no display driver.

Restart the client and use a new conversation for discovery. Confirm that the `litecua` server exposes `status` and that the [operating skill](../skills/litecua/SKILL.md) is available. Call `status` without opening a work screen. Report each check separately. If you cannot observe the restarted client, say which file and registration checks passed and which live check remains.
