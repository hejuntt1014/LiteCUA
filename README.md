<div align="center">
  <img src="assets/litecua.png" width="90" alt="LiteCUA">
  <h1>LiteCUA</h1>
  <p><strong>给 AI 一块工作屏，主屏留给你。</strong></p>
  <p>Windows 10 / 11 x64 · MCP · Agent Skill · CLI</p>
  <p><a href="https://github.com/hejuntt1014/LiteCUA/releases/download/v0.1.0-preview.1/LiteCUA.exe">下载 LiteCUA.exe</a>　·　<a href="https://github.com/hejuntt1014/LiteCUA/releases">版本与校验值</a>　·　<a href="README.en.md">English</a></p>
</div>

LiteCUA 让 Codex、Claude Code、OpenCode 和 DeepSeek Harness 使用一块 Windows 虚拟副屏。AI 能把你已经打开的窗口移过去，边看边操作。你可以在主屏继续打字，用悬浮小窗查看进度，随时按 **Esc** 停止。

比如，你可以让 AI 同时查看已经登录的后台和打开的表格，核对数据，再把两个窗口还给你。应用保留原登录状态，AI 使用你当前客户端的模型。无需安装 Hermes Lite、配置网关或另填 API Key。

<p align="center"><img src="assets/setup.png" width="620" alt="LiteCUA 设置窗口，可检测工作屏驱动并分别接入四个客户端"></p>

## 开始使用

1. 下载 [LiteCUA.exe](https://github.com/hejuntt1014/LiteCUA/releases/download/v0.1.0-preview.1/LiteCUA.exe)，在 Windows 本机双击打开。预览版应用未签名，可用 [SHA256SUMS.txt](https://github.com/hejuntt1014/LiteCUA/releases/download/v0.1.0-preview.1/SHA256SUMS.txt) 核对文件。单文件已包含 .NET 桌面运行时。
2. 点击 **安装驱动**，在 Windows 提示中确认。首次安装可能短暂闪屏。已通过 Hermes Lite 安装过兼容驱动的电脑可以直接复用。日常开关工作屏无需提权。
3. 点击常用客户端右侧的 **接入**，或选择 **接入已检测的客户端**。这会在当前用户下安装技能和本地 MCP 配置。可以关闭设置窗口。
4. 重启客户端，新建会话。选择支持看图、调用工具的模型。客户端如果要求启用本地 MCP 服务器，核对其名称为 `litecua`。

先打开一张新的空白画布，再试试这句话。

> 用 LiteCUA 把我打开的画图移到工作屏，画一座小山和太阳。完事把画图还给我，别保存，也别关掉。

工作屏只在任务期间启用。窗口操作结束后，智能体应调用 `finish` 归还窗口。MCP 连接关闭、宿主进程退出或用户按 Esc 时，控制进程也会清理。若客户端在回复结束后仍保留连接，且模型遗漏了 `finish`，可以直接按 Esc。

## 在主屏上能做什么

- **看进度**　拖动预览标题栏，拉伸边角，或在顶部提示条里隐藏、显示预览。主屏鼠标在模拟画笔工作时会有定位圈。
- **临时接手**　需要登录或人工确认时，让 AI 将相关窗口交回主屏。处理完告诉它继续，其他窗口可以留在工作屏。
- **停止操作**　按 Esc 或点击停止。任务结束时关掉虚拟副屏，保留驱动。若其他程序已占用 Esc，点击顶部停止按钮。
- **更新与断开**　下载新版本，在设置窗口点击更新。点击断开只移除 LiteCUA 管理的客户端接入项。卸载共享的显示驱动会影响使用它的其他应用。

## 接入方式

| 客户端 | 用户级 MCP 配置 | 技能目录 |
| --- | --- | --- |
| [Codex](https://developers.openai.com/codex/skills/) | `~/.codex/config.toml` | `~/.agents/skills/litecua` |
| [Claude Code](https://code.claude.com/docs/en/mcp) | `~/.claude.json` | `~/.claude/skills/litecua` |
| [OpenCode](https://opencode.ai/docs/mcp-servers/) | `~/.config/opencode/opencode.json` 或 `opencode.jsonc` | `~/.agents/skills/litecua` |
| [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/subsystems/mcp.md) | `~/.dsh/cordis.patch.yml` | `~/.agents/skills/litecua` |

`~` 表示 Windows 用户目录。共用技能目录的客户端可以同时发现同一份技能，各自的 MCP 连接单独配置。检测结果依据可执行文件和配置目录。仅在需要的客户端启用电脑控制。

其他支持本地 MCP 的客户端也可以手动接入，将以下路径改为你保留的 exe 的绝对路径。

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

[通用技能](skills/litecua/SKILL.md) · [工具与脚本示例](docs/API.md) · [构建、测试及 Hermes Lite 接入](docs/BUILD.md)

## 运行范围

- 工作屏和主屏共用一个 Windows 登录会话、焦点和剪贴板。能继续使用原来的应用，也意味着个别程序或弹窗仍可能激活自己。工作屏不能用作安全隔离。
- 预览留在本机。模型请求的截图、窗口标题和控件文本会交给客户端，可能由其发送到模型提供商。整屏截图可能包含工作屏上的其他窗口。只向可信客户端开放。
- 同一桌面同时由一个工作屏任务控制。需要正常登录、已解锁的交互桌面。锁屏、UAC 安全桌面、受保护画面、部分管理员窗口和远程桌面组合可能不可用。
- 没装驱动也可以显式选择 `window` 模式，在原位置操作选定窗口。后台输入支持程度取决于应用。遇到问题可在设置中重新检测，或运行 `.\LiteCUA.exe doctor`。

## 许可

LiteCUA 的工作屏引擎源于 [Hermes Desktop Lite](https://github.com/hejuntt1014/hermes-desktop-lite)。源码使用 [MIT 许可证](LICENSE)。虚拟显示驱动来自 [VirtualDrivers](https://github.com/VirtualDrivers/Virtual-Display-Driver)，独立指针使用 [Cua Driver](https://github.com/trycua/cua)。其他组件及素材见 [第三方声明](THIRD_PARTY_NOTICES.md)。
