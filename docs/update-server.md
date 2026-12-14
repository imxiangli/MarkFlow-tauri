# 发布 MarkFlow

在 `main` 分支提交好要发布的代码后，到项目根目录运行这一条命令。

```sh
pnpm release
```

看到版本号后，输入 **y** 并回车确认。直接回车会取消。

默认发布下一个补丁版本，例如 `1.2.1 → 1.2.2`。脚本会拉取最新代码、运行检查、同步版本号、提交并推送版本标签。GitHub 自动打包、签名并发布到本仓库。

[查看打包进度](https://github.com/imxiangli/MarkFlow-tauri/actions/workflows/release.yml) · [下载已发布版本](https://github.com/imxiangli/MarkFlow-tauri/releases)

<details>
<summary>指定版本、演练或使用 npm</summary>

| 目的 | 命令 |
| --- | --- |
| 只演练，不提交、不推送 | `pnpm release --dry-run` |
| 从 1.2.1 升到 1.3.0 | `pnpm release minor` |
| 从 1.2.1 升到 2.0.0 | `pnpm release major` |
| 指定版本号 | `pnpm release 1.3.2` |
| 使用 npm 发版 | `npm run release` |

如果推送失败，按终端提示重试推送。若 GitHub 打包失败，可以在 Actions 中重跑失败的任务，或按下文在本地补包。两种情况都无需再升版本号。

</details>

## 恢复已有版本

如果 `v2.0.3` 的 macOS 任务排队、取消或失败，先确认同次 Release 的 Windows 和 Linux 产物已经上传。用包含恢复脚本的工作区执行以下命令，换成要恢复的标签。

```sh
pnpm release --resume v2.0.3
```

脚本根据远端标签和提交 SHA 查找对应的 Release 运行，下载成功的产物，只在本机补齐缺少的 Mac 架构。构建使用该提交的临时源码副本，无需切换分支、修改版本或重新打标签，旧标签也能使用。四个平台都验证通过后，输入 `y` 才会上传并公开同一标签的 Release。恢复不会触发新的 Actions 运行，原失败记录仍会保留。

| 目的 | 命令 |
| --- | --- |
| 查看选中的运行和待构建平台 | `pnpm release --resume v2.0.3 --dry-run` |
| 只构建、下载并验签，保留本地文件 | `pnpm release --resume v2.0.3 --prepare-only` |
| 复用已准备的 Mac 包，确认后发布 | `pnpm release --resume v2.0.3` |

产物和 `latest.json` 位于 `release/<标签>/<提交 SHA>/`。再次恢复时会重新验证同一提交下的本地 Mac 包。若 Windows 或 Linux 产物缺失或已过期，需在原标签上重跑对应任务。可以在原工作流运行期间先准备文件，等它结束后再发布，避免同时上传。脚本拒绝覆盖已公开的版本或将旧版本设为最新。

## 新版本在本机构建 macOS

本地发版需要已登录的 GitHub CLI（`gh auth login`）、Actions 读取权限和仓库内容写入权限。补打 Mac 包还需要 macOS、Xcode 命令行工具、项目的构建环境及对应的更新签名私钥。先安装所需的 Rust 目标。

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
```

私钥默认取自 `~/.tauri/markflow-updater.key`，也可用 `TAURI_SIGNING_PRIVATE_KEY` 指定路径。有口令时在本机安全设置 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。请使用与该版本内置公钥配对的原私钥。

```sh
pnpm release --local-macos
```

这条命令会**创建新版本**。确认推送和发布后，脚本在版本提交中加入 `MarkFlow-macOS: local` 标记。CI 只构建 Windows 和 Linux，本机同时生成 Apple Silicon 和 Intel 的安装包及签名，等 CI 完成后合并、验签并发布。中途退出时，用 `--resume` 加已推送的标签继续。手动运行工作流时也可以勾选 `local_macos` 跳过 Mac 任务，分支运行只用于测试。

## 发布产物

[Release 工作流](../.github/workflows/release.yml) 默认在本仓库构建以下四个平台的安装包。应用通过 [latest.json](https://github.com/imxiangli/MarkFlow-tauri/releases/latest/download/latest.json) 检查更新。首次发布前，这个地址可能返回 404。

| 清单平台 | 首次安装 | 应用内更新 |
| --- | --- | --- |
| `darwin-aarch64` | `_aarch64.dmg` | `MarkFlow_aarch64.app.tar.gz` |
| `darwin-x86_64` | `_x64.dmg` | `MarkFlow_x64.app.tar.gz` |
| `windows-x86_64` | NSIS `_x64-setup.exe` | 同一份 EXE |
| `linux-x86_64` | `_amd64.AppImage` | 同一份 AppImage |

[清单脚本](../scripts/release-manifest.mjs) 核对四个平台的文件、更新包签名和签名中的版本号，再生成 `latest.json`。工作流将文件上传到草稿，全部成功后才公开并设为最新版本。失败时可重跑同一标签的工作流，已公开的版本不会被覆盖。需要回退代码时，请修复后发布更高的版本号。

## 签名与权限

- 工作流使用本仓库的 `GITHUB_TOKEN`。只有最后的发布任务需要 `contents: write`。
- [tauri.conf.json](../src-tauri/tauri.conf.json) 内置更新公钥。对应的私钥保存在仓库的 Actions Secret `TAURI_SIGNING_PRIVATE_KEY` 中。私钥有口令时一并配置 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。
- 维护者应离线备份私钥，避免将它写入仓库或构建日志。更换公钥后，使用旧公钥的安装版无法验证新签名。更新包签名与 Apple 的应用签名、公证相互独立。

持有对应私钥的维护者可以在 macOS 上本地验证正式打包流程。以下命令不会上传或发布文件。

```sh
export TAURI_SIGNING_PRIVATE_KEY="$HOME/.tauri/markflow-updater.key"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
CI=true npm run tauri -- build --ci --bundles app,dmg
```

## 客户端行为

- 开发模式和 Linux 系统包停用应用内更新。Linux 用户应通过包管理器升级，或改用 AppImage。
- 启动 10 秒后进行首次自动检查，之后每 6 小时检查一次。默认只提示，用户可在「设置 → 更新」关闭检查或开启后台下载。自动检查失败时保留当前状态。
- 手动检查会自动下载新版本。所有窗口停止编辑、保存和加载并空闲 3 秒后自动重启。点击可用版本则先刷新清单，下载验证通过后立即请求重启。下载失败可以点击重试。
- 每次安装都会经过逐窗关闭流程。保存失败或取消时不会安装，可以在本次运行中重试。已下载的更新仅保存在内存中，普通退出后需要重新下载。
- 更新清单和下载地址都必须使用 HTTPS。设置中的自定义清单地址优先于内置地址，清空即可恢复。特殊构建可通过编译期环境变量 `MARKFLOW_UPDATE_URL`、`MARKFLOW_UPDATE_PUBKEY` 覆盖默认值。客户端只接受签名有效、签名版本与清单一致且比当前版本新的 Tauri 完整包。
