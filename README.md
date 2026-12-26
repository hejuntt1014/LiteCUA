![LiteCUA · 给 AI 一块工作屏，主屏留给你](assets/litecua-banner.svg)

<p align="center">
  <a href="README.en.md">English</a> &nbsp;·&nbsp;
  <a href="https://github.com/hejuntt1014/LiteCUA/releases">下载</a> &nbsp;·&nbsp;
  <a href="docs/agent-setup.md">接入指南</a> &nbsp;·&nbsp;
  <a href="docs/API.md">API</a> &nbsp;·&nbsp;
  <a href="skills/litecua/SKILL.md">Skill</a>
</p>

**给 AI 一块工作屏，主屏留给你。** LiteCUA 让智能体在 Windows 虚拟副屏上操作你已经打开的应用。你可以继续在主屏写文档，随时查看进度，任务结束后取回窗口。

![主屏在 Hermes Lite 中切换主题和会话，右上角的 LiteCUA 工作屏预览中，LazPaint 正在画一只看晚霞的猫](assets/work-screen.webp)

[28 秒演示](assets/litecua-showcase.mp4) · [原速录屏（1 分 46 秒）](assets/litecua-realtime.mp4) · [高清截图](assets/live-preview.png)

主屏上，你在 [Hermes Lite](https://github.com/hejuntt1014/hermes-desktop-lite) 里换主题、给小猫取名、写明信片。与此同时，LiteCUA 在工作屏的 LazPaint 里继续画这只猫。两个窗口来自同一台 Windows 电脑的同步录屏。

支持 **Windows 10 / 11 x64**。单个 `LiteCUA.exe` 即可接入 Codex、Claude Code、OpenCode 和 DeepSeek Harness。使用客户端已有的模型，无需另配网关或 API 密钥。

Linux 和 macOS 版（预览）在 [`unix/`](unix/README.md)，目前由 Hermes Lite 内置使用。Linux 已在 X11 虚拟屏上实测；**macOS 只通过了编译，还没有在真机上验证过。**

## 你决定把哪些窗口交给 AI

- **保留登录状态。** 把已有的浏览器和表格移到工作屏，让 AI 对照两边的订单。也可以让指定窗口留在原位。
- **随时接手单个窗口。** 遇到登录或确认步骤，先把相关窗口交回主屏。其他窗口留在工作屏，处理完再继续。
- **看进度，随时停。** 主屏上的实时预览可以拖动、缩放和最小化。连按两次 **Esc** 或点击顶部的「停止」结束控制，归还窗口并释放工作屏。

![Hermes Lite 展开会话侧栏，右上角的工作屏预览显示画好的海边晚霞和小猫](assets/live-preview.png)

*演示中的两组操作由脚本驱动。晚霞是预先生成的 AI 底图，猫、栏杆和流星等前景由 LiteCUA 操作画笔逐笔绘制。*

## 快速开始

1. 从 [Releases](https://github.com/hejuntt1014/LiteCUA/releases) 下载 `LiteCUA.exe`，核对同一版本的 `SHA256SUMS.txt`，双击运行。
2. 在常用客户端旁点击「接入」。需要虚拟工作屏时，再点击「安装驱动」。兼容驱动可以复用，首次安装需要管理员权限。
3. 重启客户端，新建会话，选择支持图片和工具调用的模型。在 LazPaint 中新建空白画布，试试下面的指令。

> 用 LiteCUA 把 LazPaint 移到工作屏。画一只坐在栏杆上看流星的猫，用剪影表现。截图检查成品，再把窗口还给我。不要保存或关闭画布。

[下载版](https://github.com/hejuntt1014/LiteCUA/blob/v0.1.0-preview.1/README.md)为未签名的预览版。默认构建使用 VirtualDrivers。本文演示录制于 Windows 11，使用[源码构建](docs/BUILD.md#litedisplay-lab-build)和 [LiteDisplay](https://github.com/hejuntt1014/LiteDisplay) 测试驱动。

<details>
<summary><strong>GitHub CLI</strong></summary>

```powershell
$repo = 'hejuntt1014/LiteCUA'
$tag = gh release list -R $repo --exclude-drafts --limit 1 --json tagName --jq '.[0].tagName'
gh release download $tag -R $repo -p LiteCUA.exe -p SHA256SUMS.txt
Get-FileHash .\LiteCUA.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt
```

确认摘要一致后运行 `.\LiteCUA.exe install codex`。

</details>

<details>
<summary><strong>用 PowerShell 安装</strong></summary>

```powershell
$url = 'https://raw.githubusercontent.com/hejuntt1014/LiteCUA/main/install.ps1'
Invoke-WebRequest $url -OutFile .\install.ps1 -UseBasicParsing
.\install.ps1 -Client codex
```

[安装脚本](install.ps1) 下载并校验最新发布的版本，包括预览版。将 `codex` 换成 `claude`、`opencode`、`dsh` 或 `detected`。加 `-DryRun` 预览配置路径，加 `-InstallDriver` 安装工作屏驱动。

</details>

<details>
<summary><strong>手动配置其他 MCP 客户端</strong></summary>

使用本地 stdio 连接。把路径改为本机保留的程序路径。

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

支持 Agent Skills 的客户端还可以加载 [SKILL.md](skills/litecua/SKILL.md)。

</details>

<details>
<summary><strong>已下载 LiteCUA.exe，直接用命令行接入</strong></summary>

```powershell
.\LiteCUA.exe clients
.\LiteCUA.exe install detected --dry-run
.\LiteCUA.exe install codex
.\LiteCUA.exe doctor
```

`clients` 列出客户端的配置和技能路径。仅在原位操作窗口时无需安装虚拟显示驱动。

</details>

## 开发者接口

以下接口对应 `main` 分支。可通过本地 MCP 服务或 CLI 调用。

| 任务 | LiteCUA 接口 |
| --- | --- |
| 选择窗口 | 用 `windows` 定位应用，`use_window` 指定原位或工作屏。同一任务可以混用两种位置。 |
| 看懂界面 | `inspect` 可同时返回截图、控件树和字段 ID。用 `read` 读取指定字段或可见表格单元格。 |
| 执行操作 | `act` 支持点击、滚动、按路径拖动和填写表单。已确定的步骤可合并为一次 [`act_sequence`](docs/API.md#run-a-sequence)，步骤中途可以按名字等待控件出现。需要循环和判断时，可以开启 [`act_script`](docs/API.md#scripts)。 |
| 核对结果 | 将截图的 `revision` 用于下一步操作。遇到布局变化时重新观察。可[等待控件出现或画面稳定](docs/API.md#return-an-image-with-an-action)后再取图。 |
| 交接控制 | `release` 归还单个窗口，`finish` 结束任务并归还全部窗口。 |

[CLI 示例](docs/API.md#cli) · [MCP 工具](docs/API.md#mcp-tools) · [触控板支持](docs/API.md#precision-touchpads) · [构建指南](docs/BUILD.md) · [Hermes Desktop Lite](https://github.com/hejuntt1014/hermes-desktop-lite)

## 输入与隐私

- 原位控制默认使用独立指针模式。前台手势结束后，LiteCUA 会尝试恢复鼠标位置。你主动移动鼠标时，以你的操作为准。

- 工作屏和主屏共享 Windows 登录会话、焦点和剪贴板。部分应用会自行激活，显式前台输入或画笔操作可能移动系统指针。
- 预览留在本机。客户端请求的截图、窗口标题和控件文字可能发送给模型提供商。整屏截图可能包含其他窗口。
- 每个已解锁的交互桌面同时运行一个任务。管理员窗口、受保护内容和部分远程桌面环境可能无法控制。

## 更新与移除

运行新版 `.\LiteCUA.exe update all` 更新已接入的客户端。用 `.\LiteCUA.exe uninstall codex` 断开指定客户端。共用技能会在最后一个客户端断开后移除。工作屏驱动可在设置中单独卸载，卸载前请确认其他应用不再使用它。

[MIT 许可证](LICENSE) · [第三方组件](THIRD_PARTY_NOTICES.md)
