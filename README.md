<div align="center">
  <img src="docs/ui/nib-logo.png" width="96" height="96" alt="Nib logo">
  <h1>Nib</h1>
  <p><strong>轻量、克制的 Windows 原生文本编辑器</strong></p>
  <p><code>Rust</code> · <code>Win32</code> · <code>Direct2D</code> · <code>DirectWrite</code> · <code>TSF</code> · <code>tree-sitter</code></p>
  <p><strong>简体中文</strong> · <a href="README.en.md">English</a></p>
  <p>
    <a href="https://github.com/yanxici/Nib/releases/latest"><img alt="Release" src="https://img.shields.io/github/v/release/yanxici/Nib?style=flat-square&color=34d399&label=release"></a>
    <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%2011-0078D4?style=flat-square">
    <img alt="Rust" src="https://img.shields.io/badge/Rust-stable-000000?style=flat-square&logo=rust&logoColor=white">
    <img alt="License" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=flat-square">
  </p>
</div>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/ui/nib-dark-100.png">
    <source media="(prefers-color-scheme: light)" srcset="docs/ui/nib-light-100.png">
    <img src="docs/ui/nib-light-100.png" alt="Nib 编辑器界面" width="900">
  </picture>
</p>

Nib 是一个用 Rust 从零实现的 Windows 原生文本编辑器。没有 Electron，也没有 WebView：窗口、文本、光标和浮层直接由 Win32 / Direct2D / DirectWrite 绘制，中文输入走 TSF。它不试图成为 IDE，只专注于把「打开、编辑、保存」做得足够快、足够安静。

v0.1.9 的便携包约 **3.5 MB**，安装包约 **4.1 MB**。支持多标签、文件树、正则替换、跨文件查找替换、软换行、代码折叠、20 种语言高亮、双 pane 分屏、多窗口、多光标、命令面板、亮暗主题和应用内更新；50 MB 以内的文档可编辑并保持中文输入，更大的文件自动切换为只读模式。

<p align="center">
  <a href="#为什么是-nib">为什么是 Nib</a> ·
  <a href="#功能">功能</a> ·
  <a href="#截图">截图</a> ·
  <a href="#下载">下载</a> ·
  <a href="#快捷键">快捷键</a> ·
  <a href="#从源码构建">从源码构建</a> ·
  <a href="#性能">性能</a> ·
  <a href="#项目结构">项目结构</a> ·
  <a href="#已知限制">已知限制</a>
</p>

## 为什么是 Nib

- **原生，不是套壳。** 发布运行时是 Win32 + Direct2D + DirectWrite + TSF。Slint 与 winit 的早期 spike 只保留为 M0 设计验证，不参与发布；颜色、字号、间距等视觉 token 统一收敛在 `ui/tokens.slint`，由构建脚本生成给原生渲染器。
- **小，但完整。** 3.5 MB 的便携版只靠一个 `Nib.exe` 就能运行，却包含 20 种内置语言高亮、多标签、文件树、跨文件正则查找替换、软换行、代码折叠、分屏多窗口、多光标、列选择、命令面板、设置页、亮暗主题和自更新。
- **对中文输入友好。** 50 MB 以内的文档通过 TSF 局部窗口保持微软拼音等 IME 可用；内联组合、候选、提交、退格和失焦提交都做过真实窗口验证。
- **大文件不虚。** 超过 50 MB 自动以只读方式打开，UTF-8 路径使用 `CreateFileMappingW` 内存映射和稀疏行索引；100 MB 文件的应用内空闲 Private 约 19–21 MB，文档加载约 7–10 ms。

## 功能

| 模块 | 能力 |
| --- | --- |
| **文件与编码** | 打开、保存、另存为；UTF-8、UTF-8 BOM、UTF-16 LE/BE、Windows ACP/GBK、GB18030；LF/CRLF/CR 检测与转换；BOM 开关；以指定编码重新打开；原子保存；拖放打开；外部修改检测；最近文件与会话恢复 |
| **编辑** | 撤销/重做（最多 10,000 步）、剪贴板、行号、当前行高亮、括号匹配、自动缩进、跳转行、水平滚动、软换行、代码折叠 |
| **编辑命令** | 行/块注释切换、复制/删除/移动行、排序/去重/裁剪行尾、大小写转换、合并/拆分、自动闭合、当前文档词补全、Tab 宽度与空格/Tab 缩进 |
| **查找与替换** | 字面量 / 正则查找替换、区分大小写、全词匹配、`$1` 捕获组；最多 10,000 条高亮；跨文件查找替换支持 glob、流式结果、dry-run 与冲突检查 |
| **多光标** | `Alt+点击` 添加/取消光标，`Alt+拖动` 列选择；插入、删除、移动和撤销作为单个事务 |
| **工作区** | 打开文件夹、标签拖拽排序、横向滚动、全部保存/关闭、关闭其他、重开最近关闭；同进程多窗口（共享设置/主题/快捷键/最近文件）；水平/垂直双 pane 分屏（共享文档/撤销/语法/折叠，独立滚动与选择）；可拖拽侧栏（160–420 px）、文件树（懒加载 / 过滤 / 当前文件高亮） |
| **备份与恢复** | dirty 文档自动备份、崩溃恢复、外部修改冲突提示、保存/关闭后清理、按路径保留最多 3 份或 7 天 |
| **语法与主题** | Rust、JavaScript、TypeScript、TSX、Python、JSON、TOML、Markdown、C、C++、HTML、CSS、XML、YAML、Shell、Java、C#、Go、SQL、PHP；tree-sitter 后台解析与折叠；UDL 自定义语言；终端式关键词高亮规则（整行底色、自定义前景/背景色，支持 Nib TOML 与 Portix JSON 导入导出，lookbehind/反向引用正则）；浅色/暗色主题、10/11/12/13/15 px 字号、60/80/100/120/160 列行宽参考线 |
| **大文件** | ≤50 MB 可编辑并保持 TSF/IME；>50 MB 自动只读，UTF-8 走 mmap + 稀疏行索引；100 MB 实测可用 |
| **界面与更新** | 原生标题栏、统一应用内对话框、命令面板、可重绑快捷键；应用内检查/下载/SHA-256 校验/安装更新 |
| **分发** | 便携 zip、Inno Setup 安装包、`SHA256SUMS.txt`；支持安装版与便携版分别自更新 |

## 截图

<table>
  <tr>
    <td width="50%" align="center"><img src="docs/ui/nib-dark-tree-100.png" alt="文件树与多标签"><br><sub>文件树、过滤与多标签</sub></td>
    <td width="50%" align="center"><img src="docs/ui/nib-dark-multitab-100.png" alt="正则查找替换"><br><sub>字面量 / 正则查找替换</sub></td>
  </tr>
  <tr>
    <td width="50%" align="center"><img src="docs/ui/nib-light-welcome-100.png" alt="欢迎页"><br><sub>欢迎页、最近文件与快捷键提示</sub></td>
    <td width="50%" align="center"><img src="docs/ui/nib-dark-unsaved-100.png" alt="未保存确认对话框"><br><sub>统一的应用内对话框与未保存确认</sub></td>
  </tr>
</table>

## 下载

[**下载最新版 v0.1.9 →**](https://github.com/yanxici/Nib/releases/latest)

| 方式 | 文件 | 说明 |
| --- | --- | --- |
| 便携版 | `Nib-0.1.9-portable.zip` | 解压即用。设置、会话与数据保存在程序旁的 `NibData\` |
| 安装版 | `Nib-Setup-0.1.9.exe` | 安装到 `%LOCALAPPDATA%\Programs\Nib`，设置保存在 `%APPDATA%\Nib` |
| 校验 | `SHA256SUMS.txt` | 下载后可用 `Get-FileHash -Algorithm SHA256` 校验 |

> [!WARNING]
> 当前 release 未做代码签名。Windows SmartScreen 可能显示「未知发布者」，选择「更多信息 → 仍要运行」即可。

Nib 默认在启动时检查更新，也可以在设置中关闭，或按 `Ctrl+Shift+U` 手动检查。安装版会下载并校验 `Nib-Setup-*.exe` 后静默启动安装器；便携版会下载 zip，退出后在原目录替换文件。

## 快捷键

| 操作 | 默认快捷键 |
| --- | --- |
| 新建 / 打开 / 保存 / 另存为 | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` |
| 查找 / 替换 / 转到行 | `Ctrl+F` / `Ctrl+H` / `Ctrl+G` |
| 命令面板 / 设置 | `Ctrl+Shift+P` / `Ctrl+,` |
| 下一个 / 上一个标签 | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| 关闭标签 | `Ctrl+W` |
| 切换浅色/暗色 | `Ctrl+Shift+D` |
| 检查更新 | `Ctrl+Shift+U` |
| 添加光标 / 列选择 | `Alt+点击` / `Alt+拖动` |
| 缩进 / 反缩进 | `Tab` / `Shift+Tab` |

所有可配置动作都可以在设置页重新绑定，修改立即写入本地的 `settings.toml`。

## 从源码构建

### 环境要求

- Windows 11 x64（当前发布只在 Windows 11 26200 上验证；Windows 10 尚未实机验证）
- Rust stable（仓库通过 `rust-toolchain.toml` 固定为 stable）
- Visual Studio 2022 Build Tools，勾选「使用 C++ 的桌面开发」与 Windows SDK

### 构建与运行

```powershell
cargo build -p nib-app --release
target\release\nib-app.exe

# 以暗色主题启动
target\release\nib-app.exe --theme=dark

# 启动时打开指定文件
$env:NIB_OPEN_PATH = "D:\path\to\file.txt"
target\release\nib-app.exe
```

### 打包

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\smoke_install.ps1
```

`scripts\package.ps1` 会生成 `dist\Nib-0.1.9-portable.zip`、`dist\Nib-Setup-0.1.9.exe` 和 `dist\SHA256SUMS.txt`，并运行便携版冒烟测试。生成安装包需要安装 Inno Setup 6；找不到 `ISCC.exe` 时脚本只会生成便携包并给出警告。

### 检查

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

也可以运行 `scripts\ci.ps1 -SkipBench` 一次完成格式化、Clippy 和测试。完整的 `scripts\ci.ps1` 还会执行 Criterion 基准门禁，对共享桌面的负载比较敏感，原始数据保存在 `docs/metrics/`。

## 性能

| 场景 | 实测 | 说明 |
| --- | ---: | --- |
| 便携包 / 安装包 | 3.5 MB / 4.1 MB | v0.1.9 release（含 20 种内置语言语法） |
| 100 MB 只读文档加载 | 6.9–10.2 ms | mmap + 稀疏行索引；不含首帧 |
| 100 MB 只读空闲 Private | 19.2–20.8 MB | 应用内采样 |
| 10 万行连续输入 | render p95 5.3–7.8 ms；key p95 8.7–13.2 ms | 三次复测区间 |
| 10 万行滚动 | render p95 9.2–9.5 ms；key p95 9.0–10.2 ms | 同上 |

测试机为 i5-1340P、Windows 11 26200、150% 缩放、共享桌面；完整原始数据见 `docs/metrics/`，里程碑报告见 `docs/m4-report.md`。冷启动仍有优化空间：当前 p50 约 314 ms，目标是 ≤200 ms。

## 项目结构

| 路径 | 内容 |
| --- | --- |
| `crates/nib-core/` | Rope 缓冲区、文本位置、行索引、查找/替换 |
| `crates/nib-syntax/` | tree-sitter 工作线程与可见行样式 |
| `crates/nib-app/` | Win32 + Direct2D/DirectWrite + TSF 编辑器、对话框、设置与更新器 |
| `crates/nib-ui/` | M0 设计验证、主题解析与视口测试（非发布运行时） |
| `ui/tokens.slint` | 颜色、字号、间距、圆角等设计 token 的单一来源 |
| `scripts/` | 构建、打包、冒烟、基准、截图与 UI 检查脚本 |
| `docs/` | M0–M4 报告、性能数据、截图与已知缺口 |

## 文档

- [M0：渲染运行时决策](docs/m0-spike.md)
- [M1：编辑与大文件](docs/m1-report.md)
- [M2：多文档与编辑体验](docs/m2-report.md)
- [M3：语法与主题](docs/m3-report.md)
- [M4：打磨与发布](docs/m4-report.md)
- [P0 + P1 实施与验收](docs/p0-p1-report.md)
- [关键词高亮规则](docs/keyword-highlights.md)
- [UI 审核与截图证据](docs/ui-review.md)
- [已知缺口](docs/known-gaps.md)

## 已知限制

- 目前只在 Windows 11 26200 上做过完整实机验证，尚未覆盖 Windows 10 与全新机器安装。
- 发布文件未做 Authenticode 签名，SmartScreen 会提示未知发布者。
- 超过 50 MB 的文件自动只读；暂时没有手动解除只读的入口。
- 超过 16 MB 的文件不做语法高亮；超过 32 MB 只能查找，不能替换。
- 冷启动 p50 约 268–276 ms（p95 约 279–312 ms），尚未达到 200 ms 目标；100 MB 受控滚动帧间隔 p95 约 11.3 ms，但进程到首帧在 239–374 ms 间波动。
- 还没有插件系统、完整菜单栏/右键菜单和完整无障碍树；分屏最多两个 pane，且没有 divider 拖动。

## 参与贡献

Issues 和 PR 都欢迎。提交前建议运行：

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

涉及 UI 的改动请尽量附上截图，并确认 `scripts\ui_check.py` 的 DPI 像素检查仍然通过。

## 许可证

以 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE) 双许可发布，任选其一。

<p align="center"><sub>Nib —— 用 Rust 写给 Windows 的一支笔。</sub></p>
