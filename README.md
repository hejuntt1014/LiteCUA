<p align="center"><img src="assets/litecua.png" width="76" alt=""></p>
<h1 align="center">LiteCUA</h1>
<p align="center">Windows 桌面自动化工具，支持 MCP、命令行和 Agent Skills</p>
<p align="center">
  <a href="https://github.com/hejuntt1014/LiteCUA/releases">下载 Windows x64 版</a> ·
  <a href="docs/agent-setup.md">让智能体安装</a> ·
  <a href="docs/API.md">API</a> ·
  <a href="README.en.md">English</a>
</p>

LiteCUA 让 Codex、Claude Code、OpenCode 和 DeepSeek Harness 操作已经打开的 Windows 应用。你可以把浏览器和表格交给智能体，在虚拟副屏上核对订单，同时在主屏继续工作。应用保留原来的登录状态，任务结束后窗口回到原位。

支持 Windows 10 和 11 x64。单文件运行，使用现有客户端的模型，无需另配网关或 API 密钥。

## 安装

**图形界面**　从 [Releases](https://github.com/hejuntt1014/LiteCUA/releases) 下载 `LiteCUA.exe`，双击打开。在需要使用的客户端旁点击 **接入**。要使用虚拟副屏，再点击 **安装驱动**。已有兼容驱动时可直接复用。

**PowerShell** 　以下命令在 Windows 本机为当前用户接入 Codex。可将 `codex` 换成 `claude`、`opencode`、`dsh`，或用 `detected` 接入已检测到的客户端。

```powershell
$url = 'https://raw.githubusercontent.com/hejuntt1014/LiteCUA/main/install.ps1'
Invoke-WebRequest $url -OutFile .\install.ps1 -UseBasicParsing
.\install.ps1 -Client codex
```

[安装脚本](install.ps1) 下载并验证最新发布的 Windows 程序，包括预览版。加 `-DryRun` 可预览配置路径，加 `-InstallDriver` 可同时安装工作屏驱动。安装驱动需要管理员权限，屏幕可能短暂闪烁。

<details>
<summary><strong>查看安装界面</strong></summary>

<p align="center"><img src="assets/setup.png" width="570" alt="查看安装界面"></p>

界面跟随 Windows 显示语言。运行 `.\LiteCUA.exe setup --lang en` 或 `.\LiteCUA.exe setup --lang zh` 可临时指定语言。

</details>

<details>
<summary><strong>已下载 exe，直接用命令行接入</strong></summary>

```powershell
.\LiteCUA.exe clients
.\LiteCUA.exe install detected --dry-run
.\LiteCUA.exe install codex
.\LiteCUA.exe doctor
```

`clients` 列出客户端状态、MCP 配置文件和技能路径。只在原位置操作窗口时可跳过驱动安装。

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

确认摘要一致后运行 `.\LiteCUA.exe install codex`。

</details>

<details>
<summary><strong>手动接入其他 MCP 客户端</strong></summary>

使用本机 stdio 连接。把示例路径改成实际保留的 exe 路径。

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

支持 Agent Skills 的客户端还可加载 [SKILL.md](skills/litecua/SKILL.md)。

</details>

## 第一次使用

重启客户端，新建会话，选择支持看图和工具调用的模型。打开一张空白画布，试试这条指令。

> 用 LiteCUA 把我打开的画图移到工作屏，画一个圆。截图确认画好了，把窗口还给我。不要保存或关闭画图。

右上角的预览窗可以拖动、缩放或最小化。需要登录时，智能体可以只交回相关窗口。按 **Esc** 或点击顶部的 **停止** 结束控制。

连续操作可以用 [`act_sequence`](docs/API.md#run-a-sequence) 一次完成，最后[返回一张截图](docs/API.md#return-an-image-with-an-action)。如果下一步取决于页面内容，可以等指定窗口或控件出现后再继续。`inspect` 能同时返回控件和截图，方便核对位置。

## 让智能体安装

把这段话发给客户端。

```text
阅读 https://github.com/hejuntt1014/LiteCUA/blob/main/docs/agent-setup.md
在这台 Windows 电脑上为当前客户端安装 LiteCUA，检查 MCP 连接和技能文件。
```

## 更新与移除

运行新版 `.\LiteCUA.exe update all` 更新已接入的客户端。运行 `.\LiteCUA.exe uninstall codex` 断开指定客户端。共用的技能在最后一个客户端断开后移除。工作屏驱动可在设置窗口单独卸载。

## 使用边界

- 工作屏使用触控输入时，LiteCUA 可为兼容的[精确式触控板](docs/API.md#precision-touchpads)补偿丢失的移动、点击、按压拖动和双指纵向滚动。
- 工作屏与主屏共享 Windows 登录会话、焦点和剪贴板。应用可能自行激活，部分自绘控件会忽略后台输入。
- 预览留在本机。客户端请求的截图、窗口标题和控件文字可能发送给模型提供商。整屏截图可能包含其他窗口。
- 需要已解锁的交互桌面。同一桌面一次运行一个工作屏任务。部分管理员窗口、受保护画面和远程桌面环境不支持控制。

[操作手册](docs/API.md) · [从源码构建](docs/BUILD.md) · [Hermes Desktop Lite](https://github.com/hejuntt1014/hermes-desktop-lite) · [MIT](LICENSE) · [第三方组件](THIRD_PARTY_NOTICES.md)
