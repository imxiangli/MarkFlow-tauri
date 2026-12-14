# D6 Windows 安装验收

2026-12-14 在 WorkDesk 03 的 Windows 11 专业版 ARM64（10.0.26300）上运行 1.2.1 x64 NSIS 调试包。系统已安装 MarkFlow 1.0.0。本次使用当前用户的独立临时目录，安装参数为 `/S /NS /D=<临时安装目录>`，卸载参数为 `/S`。

安装包 `MarkFlow_1.2.1_x64-setup.exe` 在宿主机和 Windows 上的 SHA-256 均为 `9cc811e5183e27c47771c29e20141c9111e56109ce82dc4c22856b74176fa078`。

| 检查 | 实测结果 |
| --- | --- |
| 安装 | 退出码 0。主程序版本 1.2.1，包含 WebView2Loader.dll、LICENSE、THIRD_PARTY_NOTICES.md 和卸载程序。 |
| 文件关联 | 对照 [NSIS 清单](../src-tauri/installer.nsh) 逐项检查 59 种扩展名的 FileAssociations、OpenWithProgids、DefaultIcon 和带引号的打开命令。全部匹配。文件、目录和目录背景三个菜单的命令与图标路径均正确。 |
| 默认应用 | 在资源管理器打开 [程序使用的系统 URI](../src-tauri/src/default_app.rs#L122) `ms-settings:defaultapps`，搜索 mark 可见 MarkFlow Tauri 和应用图标。详情页列出 .bash、.c、.cc、.cfg 等类型。未手动改写默认值。 |
| 图标与启动 | Windows 从主程序提取到 32×32 图标。冷启动打开「中文 空格 #1.md」，显示 D6 cold start。再次启动打开「第二份 D6.mdx」，原窗口保留首个标签并显示 D6 second instance。第二进程以 0 退出，原进程仍在运行。 |
| 卸载 | 主程序与卸载器退出码均为 0。主程序、RegisteredApplications 对应值、Capabilities、59 个 ProgID 及其打开方式注册和三个菜单项均已移除。安装后和卸载后两次比对当前用户的扩展名默认值及 UserChoice ProgId，均与安装前一致。 |
| 旧版共存 | 卸载后仍有 1.0.0 安装记录，公共桌面和开始菜单快捷方式的目标文件均存在，版本均为 1.0.0.0。临时测试目录已清理。 |

调试包按设计禁用应用内的“打开系统默认应用设置”按钮，本次验证了禁用提示和系统 URI。正式发布时应在签名 Release 包中点击该按钮复核跳转。本次没有覆盖原生 x64 系统或覆盖升级安装。
