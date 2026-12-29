# MarkFlow

**MarkFlow 是一款用于阅读和编辑本地 Markdown 文件的桌面应用。** 把 `README.md` 或整个笔记文件夹拖进窗口就能打开，无需导入。保存时，修改直接写回原文件。

**[Sublime Text](https://www.sublimetext.com/) 的编辑手感，专为 Markdown 打造的阅读体验。**

熟悉的快速打开和多光标编辑，在 MarkFlow 里也能用。按 `⌘P` 或 `Ctrl+P`，输入 `README@下载安装` 并回车，就能直接跳到下方的安装说明。在编辑模式中选中一个术语，连按 `⌘D` 或 `Ctrl+D` 逐个选中其他匹配项，输入一次就能同时修改多处。

读到需要修改的地方，**双击文字就能原地编辑**。页面保持阅读时的排版，段落、标题、列表项和表格单元格都可以直接改；代码块和图表可右键选择「编辑此块」。写技术文档时，切到**分栏**，左边写 Markdown，右边实时预览公式和图表。在已保存的文档源码中粘贴截图，MarkFlow 会自动保存图片并插入链接。这些功能都无需安装插件。

[下载安装](#下载安装) · [快速上手](#快速上手) · [Markdown 语法示例](docs/markdown-guide.zh-CN.md) · [快捷键](docs/shortcuts.md) · [从源码运行](#从源码运行) · [功能对齐路线图](ROADMAP.md)

![MarkFlow 分栏模式，左侧是文件树，中间是 Markdown 源码，右侧实时显示 Mermaid 流程图和时序图](docs/screenshot.png)

## 下载安装

从本仓库的 [GitHub Releases](https://github.com/imxiangli/MarkFlow-tauri/releases/latest) 下载对应系统和处理器的安装包，无需安装 Node.js、npm 或 Rust。

| 平台 | 系统要求（建议配置） | 安装方式 |
| --- | --- | --- |
| macOS | macOS 11 及以上，搭配 [Safari 16.4](https://webkit.org/blog/13966/webkit-features-in-safari-16-4/) 或更高版本。 | Apple 芯片选 `_aarch64.dmg`，Intel 芯片选 `_x64.dmg`。打开后把 MarkFlow 拖到「应用程序」文件夹。 |
| Windows x64 | Windows 10 或 11，需要 [WebView2 运行时](https://v2.tauri.app/distribute/windows-installer/#downloaded-bootstrapper)。 | 运行 `_x64-setup.exe`。若缺少 WebView2，安装程序会联网下载并安装。 |
| Linux x86_64 | 推荐 Ubuntu 24.04 或更高版本，需支持 [FUSE](https://docs.appimage.org/user-guide/troubleshooting/fuse.html)。 | 下载 `_amd64.AppImage`，赋予文件执行权限后运行。 |

建议配备 **4 GB 及以上内存**，为安装和更新预留 **500 MB 磁盘空间**。最低配置尚未逐项验证。

阅读和编辑本地 Markdown 文件可离线进行，检查和下载更新需要联网。

**macOS 首次安装**时，请先确认安装包来自上方的官方发布页。当前版本未经 Apple 公证，需要在「终端」中执行以下命令，移除 MarkFlow 的隔离属性，然后从「应用程序」中打开它。

```sh
sudo xattr -rd com.apple.quarantine /Applications/MarkFlow\.app
```

## 自动更新

MarkFlow 默认在启动 10 秒后检查更新，之后每 6 小时检查一次。发现新版本时，点击状态栏的「更新到 v…」即可下载并重启。也可以在「设置 → 更新」开启后台下载，下载完成后自行选择重启时间。

点击状态栏版本号或菜单里的「检查更新…」会手动检查并自动下载新版本。所有窗口保存完毕、空闲 3 秒后，MarkFlow 会自动重启。也可以点击「重启以更新」立即进入保存确认流程。取消关闭会保留当前进程已下载的更新。

维护者在 `main` 上提交代码后，运行 **`pnpm release`**，输入 `y` 确认即可发版。要在本机打包 macOS，可用 `pnpm release --local-macos`。已有标签的构建中断时，用 `pnpm release --resume v2.0.3` 继续该版本。详见[发版说明](docs/update-server.md)。

## 快速上手

在欢迎页打开「Markdown 语法示例」，用窗口右上角的三个按钮切换视图。

| 视图 | 适合做什么 | 在示例中试一试 |
| --- | --- | --- |
| **阅读** | 通读文档、随手修改 | 双击一段文字直接修改，按回车或点击别处完成。也可以直接勾选任务列表中的待办项。 |
| **编辑** | 直接编辑 Markdown 源码 | 从 Excel 复制多行多列数据，粘贴到正文中，自动生成 Markdown 表格。 |
| **分栏** | 边写边看效果 | 找到「Mermaid 流程图」，把左侧的 `A[打开文件夹]` 改成 `A[打开项目]`，右侧的流程图会随之更新。 |

按 `⌘S`（macOS）或 `Ctrl+S`（Windows / Linux），就能把修改后的示例保存为自己的 `.md` 文件。

直接启动 MarkFlow 时，默认恢复上次退出时各个窗口的文件夹、标签顺序、当前文档和阅读或编辑位置。macOS 关闭最后一个窗口后，从 Dock 重开也会恢复。未保存的修改可在关闭时选择「暂存」保留。双击文件启动时会直接打开指定文件。

## 查找和关联文档

打开文件夹后，用侧边栏的「大纲」浏览当前文档的章节，用「搜索」跨文件查找正文。

想直接跳到某一节，可以按 `⌘P` 或 `Ctrl+P` 调出「快速打开」。

- **只记得标题**时，输入 `#快速上手`，在整个文件夹中搜索章节标题。
- **知道文件名**时，输入 `README@快速上手`，直接跳到这份 README 的「快速上手」。

常用的章节可以写成链接。例如，在笔记里写下 `[[会议纪要#待办事项]]`，阅读时点击就能跳到 `会议纪要.md` 的「待办事项」一节。

## 配图与分享

- 在已保存文档的源码中**粘贴截图**，MarkFlow 会把图片保存到文档旁的 `assets/` 目录，并插入相对路径链接。保存目录可在设置中更改。
- **分栏预览**会跟随源码同步滚动，方便对照查看高亮代码、数学公式和 Mermaid、Graphviz、ECharts 图表。
- 从「文件」菜单**导出 HTML**，对方就能用浏览器阅读。若文档引用了本地图片，分享时请一并附上并保留相对路径。当前仅 macOS 支持直接导出 PDF。

## 快捷键

按 `⇧⌘P` 或 `Ctrl+Shift+P` 打开命令面板，输入命令名称即可查看快捷键或执行命令。

<details>
<summary>展开常用快捷键</summary>

<!-- shortcuts:start -->
| 命令 | macOS | Windows / Linux |
| --- | --- | --- |
| 快速打开… | ⌘P | Ctrl+P |
| 命令面板… | ⇧⌘P | Ctrl+Shift+P |
| 跳转到标题… | ⌘R | Ctrl+R |
| 跳转到行… | ⌃G | Ctrl+G |
| 在文件夹中搜索 | ⇧⌘F | Ctrl+Shift+F |
| 查找 | ⌘F | Ctrl+F |
| 替换… | ⌥⌘F | Ctrl+H |
| 保存 | ⌘S | Ctrl+S |
| 切换阅读/编辑 | ⌥⌘E | Ctrl+Alt+E |
| 阅读模式 | ⌥⌘1 | Ctrl+Alt+1 或 Alt+Shift+1 |
| 编辑模式 | ⌥⌘2 | Ctrl+Alt+2 或 Alt+Shift+2 |
| 分栏模式 | ⌥⌘3 | Ctrl+Alt+3 或 Alt+Shift+3 |
| 切换侧边栏 | ⌘\\ 或 ⌘K ⌘B | Ctrl+\\ 或 Ctrl+K Ctrl+B |
| 专注模式 | ⌃⇧⌘F | Shift+F11 |
| 加粗 | ⌘B | Ctrl+B |
| 斜体 | ⌘I | Ctrl+I |
| 超链接 | ⌥⌘K | Ctrl+Alt+K |
| 行内代码 | ⌃\` | Ctrl+\` |
| 标题 1–6 | ⌃⌘1 … ⌃⌘6 | Ctrl+1 … Ctrl+6 |
| 选中下一个相同项 | ⌘D | Ctrl+D |
| 拆分为多行光标 | ⇧⌘L | Ctrl+Shift+L |
| 复制行 / 选区 | ⇧⌘D | Ctrl+Shift+D |
| 上移行 | ⌃⌘↑ | Ctrl+Shift+Up |
| 下移行 | ⌃⌘↓ | Ctrl+Shift+Down |
| 切换注释 | ⌘/ | Ctrl+/ |
| 转为大写 | ⌘K ⌘U | Ctrl+K Ctrl+U |
| 后退 | ⌃- | Alt+- |
| 添加 / 取消书签 | ⌘F2 | Ctrl+F2 |
| 下一个标签页 | ⌥⌘→ 或 ⇧⌘\] 或 ⌃⇥ | Ctrl+PageDown 或 Ctrl+Tab |

完整列表见 [docs/shortcuts.md](docs/shortcuts.md)，也可以按 ⇧⌘P / Ctrl+Shift+P 打开命令面板查看。
<!-- shortcuts:end -->

</details>

## 从源码运行

准备好 Node.js（推荐 24）、npm 和 Rust，并按 [Tauri 2 前置要求](https://v2.tauri.app/zh-cn/start/prerequisites/) 安装对应系统的依赖。在项目根目录执行以下命令启动桌面应用。

```sh
npm ci
npm run tauri dev
```

本地试打包可运行 `npm run tauri -- build --no-sign`，构建产物位于 `src-tauri/target/release/bundle/`。正式发版默认由本仓库的 [Release 工作流](.github/workflows/release.yml) 构建并生成更新签名。

## 迁入旧版数据

在「设置 → 高级」选择「导入旧版 MarkFlow 数据」，选择包含 `markflow-config.json` 或 `backups` 的旧版数据目录。macOS 通常位于 `~/Library/Application Support/MarkFlow`。导入会应用旧版偏好，保留当前更新地址，并在最近记录未满 20 条时追加旧记录。下次启动会合并会话，恢复未保存的草稿。每个配置目录仅导入一次，原目录保持不变。

## 许可证

本项目采用 [MIT 许可证](LICENSE)。第三方依赖的许可信息见 [第三方声明](THIRD_PARTY_NOTICES.md)。
