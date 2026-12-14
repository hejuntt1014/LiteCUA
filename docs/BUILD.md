# Building LiteCUA

Use Windows x64, .NET SDK 8.0.4xx and PowerShell 7. Node.js 20 or newer runs the stdio tests. End users only need the release executable.

```powershell
.\scripts\build.ps1
.\dist\LiteCUA.exe version
dotnet run --project tests/Touchpad -c Release
dotnet run --project tests/PreviewProbe -c Release -- --geometry-only
.\tests\install.ps1
node tests/mcp.mjs --smoke
```

The build restores Windows runtime packs and checks the SHA-256 of the device archives. The two display packages come from VirtualDrivers. The independent cursor uses Cua Driver 0.52.0 with the Windows patches from [Hermes Desktop Lite](https://github.com/hejuntt1014/hermes-desktop-lite/tree/fcade1ade040b19dea90e5e8e910df6647d45b54/scripts). The build extracts just the cursor executable and notices from the pinned client archive. [prepare.ps1](../scripts/prepare.ps1) lists the exact sources and checksums. You can pre-populate `cache` with the same three archives. The executable embeds the driver packages and selects one at setup time. The independent cursor executable is extracted on first use under the current user's local application data.

The build writes `dist/LiteCUA.exe` and `dist/SHA256SUMS.txt`. The touchpad checks use synthetic contacts. The geometry check evaluates the glow without opening any windows.

## Interactive checks

Use a signed-in Windows test desktop. Leave unrelated apps and private data off the virtual display. These tests create their own fixture windows and temporarily change the display layout. Install the work-screen driver in LiteCUA before the virtual tests. Run tests sequentially.

```powershell
dotnet build work-screen/tests/Fixture -c Release
node tests/mcp.mjs
node tests/mcp.mjs --feedback
node tests/mcp.mjs --sequence
node tests/mcp.mjs --sequence --virtual
node tests/mcp.mjs --virtual
.\work-screen\tests\run.ps1 -Virtual
```

The MCP test exercises discovery, real PNG responses, app state changes, stale-revision rejection, cancellation, clean disconnect and abrupt MCP process exit. The PowerShell suite covers display and window coordinates, two overlapping applications, a hung UIA provider, the independent pointer and placement restoration. Use `-Pointer` instead of `-Virtual` to test the visible mouse locator. Keep the cursor in the middle of the primary screen. If Windows does not focus the new probe, click its blank green region once when prompted. The test measures contrast on both sides of the pointer without saving screen images. Press Esc to abort an active control session.

The [Codex check](../tests/codex.mjs) runs `node tests/codex.mjs ABSOLUTE_TEST_HOME` with an isolated Codex installation. Run `LiteCUA.exe install codex --home ABSOLUTE_TEST_HOME` first. It uses an ephemeral app-server thread with no model turn. The [DSH check](../tests/dsh.mjs) runs with the matching DSH packages, `yaml` and an isolated DSH home populated by the installer. Run both from a test account or temporary home. The installed client CLIs can also check registration with `claude mcp list` and `opencode mcp list`. OpenCode may need a moment to start the local service.

## Source layout

- `src` hosts the standalone setup UI, client configuration, MCP service, app resources and control indicator.
- `work-screen` contains the Windows engine, window ownership and coordinate checks, UIA probe, pen and pointer handling, preview and display driver management.
- `skills/litecua` contains the common operating instructions. An installed copy names the local executable.
- `scripts/icon.ps1` renders the application icon.

## Hermes Desktop Lite

Both builds compile the same engine sources. The `LITECUA` build hosts its own stop key, preview and client lifecycle. The embedded build uses the parent application's session binding, preview commands and device protocol. A common per-desktop mutex prevents simultaneous control. Each host uses its own IPC endpoint.

Run `./scripts/build-engine.ps1` to produce `artifacts/work-screen-x64.zip`. Pass `-Output` to select the destination in a Hermes Desktop Lite checkout, under `assets/device/work-screen-x64.zip`. Then run `cargo build --locked --release --bin hermes-desktop-lite` in that checkout. The embedded application uses its existing framework-dependent runtime and Cua package. It does not need a separate LiteCUA installation.
