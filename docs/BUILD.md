# Building LiteCUA

Use Windows x64, Rust stable (MSVC), Visual Studio C++ Build Tools with the Windows SDK, and PowerShell 7. The optional interactive test windows require the .NET 8 SDK. Node.js 20 or newer runs the stdio tests. End users only need the release executable.

```powershell
.\scripts\build.ps1
.\dist\LiteCUA.exe version
.\tests\install.ps1
node tests/mcp.mjs --smoke
```

The build verifies both VirtualDrivers display archives. [prepare.ps1](../scripts/prepare.ps1) lists their sources and SHA-256 digests. You can pre-populate `cache` with the two archives. The executable selects the display package at setup time. The control worker renders the agent pointer in a small click-through window.

The build writes `dist/LiteCUA.exe` and `dist/SHA256SUMS.txt`.

## LiteDisplay lab build

Use a separate Windows test desktop with the LiteDisplay driver installed. The build uses the LiteDisplay 0.7.0 Rust SDK and the protocol 1 driver. The driver, certificates and installation tools stay outside the executable. Regular builds use VirtualDrivers.

```powershell
.\scripts\build.ps1 -LiteDisplaySdk ..\LiteDisplay
$env:LITECUA_BIN = (Resolve-Path .\artifacts\litedisplay\LiteCUA.exe).Path
& $env:LITECUA_BIN diagnose
& $env:LITECUA_BIN status
```

The SDK uses a separate Cargo manifest under `native/target/litedisplay` and the dependency versions in `native/Cargo.litedisplay.lock`. Use the same source checkout for the SDK and its driver limits. To refresh the lab lock after dependency changes, generate the manifest with `scripts/litedisplay-manifest.ps1`, run Cargo against that manifest, and review the resulting lock before copying it back.

The work screen defaults to 1920×1080 at 60 Hz. To request a different mode, set `$env:LITECUA_DISPLAY_MODE = '1600x900@60'` before starting the worker. Check `display_backend`, the display marked `owned_virtual` and `litedisplay.capture` in `status`. A driver check only verifies the interface. A work session requires a live extended desktop and a first frame. If `display_first_frame_timeout` occurs, check the local console and retry after it is awake and unlocked.

Use the fixture below to run `node tests/mcp.mjs --virtual --sequence` and `node tests/mcp.mjs --virtual`. Close all work sessions before switching builds. The SDK owns only the leased output. Whole-display captures use the SDK, individual windows retain their window capture path, and preview uses the local compositor.

## Interactive checks

Use a signed-in Windows test desktop. Leave unrelated apps and private data off the virtual display. These tests create their own fixture windows and temporarily change the display layout. Install the work-screen driver in LiteCUA before the virtual tests. Run tests sequentially.

```powershell
dotnet build work-screen/tests/Fixture -c Release
node tests/mcp.mjs
node tests/mcp.mjs --feedback
node tests/mcp.mjs --sequence
node tests/mcp.mjs --targeting
node tests/mcp.mjs --native-input
node tests/mcp.mjs --pointer-modes
node tests/mcp.mjs --sequence --virtual
node tests/mcp.mjs --sequence --virtual --system-dpi
node tests/mcp.mjs --virtual
.\work-screen\tests\run.ps1 -Virtual
```

The MCP test exercises discovery, real PNG responses, app state changes, stale-revision rejection, cancellation, clean disconnect and abrupt MCP process exit. The PowerShell suite covers display and window coordinates, two overlapping applications, a hung UIA provider, the independent pointer and placement restoration. Use `-Pointer` instead of `-Virtual` to test the visible mouse locator. Keep the cursor in the middle of the primary screen. If Windows does not focus the new probe, click its blank green region once when prompted. The test measures contrast on both sides of the pointer without saving screen images. Press Esc twice to abort an active control session.

[`tests/bench.mjs`](../tests/bench.mjs) measures whole tasks on a local page in Microsoft Edge: time, tool calls, images and whether the page ended in the right state. By default it is scripted and calls no model. `node tests/bench.mjs --agent claude` or `--agent codex` lets that client do the tasks, which uses its quota or costs money. Repeat `--exe` to compare builds and use `--runs` for more than one sample.

The [Codex check](../tests/codex.mjs) runs `node tests/codex.mjs ABSOLUTE_TEST_HOME` with an isolated Codex installation. Run `LiteCUA.exe install codex --home ABSOLUTE_TEST_HOME` first. It uses an ephemeral app-server thread with no model turn. The [DSH check](../tests/dsh.mjs) runs with the matching DSH packages, `yaml` and an isolated DSH home populated by the installer. Run both from a test account or temporary home. The installed client CLIs can also check registration with `claude mcp list` and `opencode mcp list`. OpenCode may need a moment to start the local service.

## Source layout

The Rust crate in `native/` builds both executables. The default build serves MCP, CLI and client setup. The `hermes` feature adds the gateway endpoint, turn lifetime and preview transport. Both use a per-desktop mutex. The UI Automation provider runs in a bounded child process.

Run `./scripts/build-engine.ps1` to produce `artifacts/work-screen-x64.zip` for Hermes Desktop Lite. The Lite repository embeds that archive directly. To rebuild it there, run `./scripts/pack-work-screen.ps1 -LiteCUA <path-to-LiteCUA>` before building the client.
