# Nib

**极简、克制的 Markdown 与大文本工作台**

`v0.3.7` · `Rust` · `GPUI` · `Windows 11` · `MIT / Apache-2.0`

简体中文 · [English](README.en.md)

Nib 是一个用纯 Rust 编写、基于 GPUI 原生 GPU 渲染的 Windows 桌面工作台，专注于 Markdown 写作与大文本阅读。没有 Electron，也没有 WebView：窗口、排版、滚动与动效全部由 Rust 直接驱动 GPU 完成，并针对 Windows 上的中文与代码渲染做了底层优化。

v0.2.0 围绕「安静的写作体验」重构：Markdown 提供即时、分栏、阅读、源码四种视图；内置 4×2 明暗配色主题与可选液态玻璃外壳；512 KB–256 MiB 文件直接分块流式进入可编辑编辑器（带多标签 512 MiB 内存预算护栏），超过 256 MiB 或超预算文件自动切换只读零拷贝内存映射。

## 为什么是 Nib

- **原生 GPU 渲染，不是套壳。** 纯 Rust + GPUI（`gpui 0.3` / `gpui-component 1.0`），基于 Direct3D 11 直接绘制，无 Electron、无 WebView。
- **Markdown 优先，克制安静。** Typora 风格块级即时渲染、分栏对照、居中阅读纸面与 syntect 语法高亮源码编辑器，写作用一种视图，校对换另一种视图。
- **大文件不虚。** 512 KB–256 MiB 采用 256 KB 分块流式编辑器：2 MiB 以上直接写入 Rope（后台追加不进撤销栈、不重置选区，边加载边编辑也不丢尾部内容）；多个可编辑标签合计超过 512 MiB 软预算时新文件自动回退只读 mmap。
- **WPS / Office 顺滑可读。** 除 PDF 外，自动以纯 Rust 提取 `.wps/.et/.dps/.ofd/.doc/.docx/.xls/.xlsx/.ppt/.pptx/.odt/.rtf` 纯文本按记事本模式阅读（保存自动另存为 `.txt`，不覆盖原文件）；PDF 与其他二进制自动走安全决策卡片与虚拟化十六进制查看器，绝不卡死出乱码。
- **Windows 中文排版打磨。** 通过 `vendor/` 最小补丁实现 DirectWrite 2D 对称抗锯齿、ClearType 对比度钳制、现代中文字体回退链与 500/600 字重保留。

## 核心特性

| 模块 | 能力 |
| --- | --- |
| **Markdown 写作** | 即时 / 分栏 / 阅读 / 源码四种视图；YAML Frontmatter 卡片；本地相对路径图片；可点击任务列表复选框（写回源文件）；实时大纲；字数与阅读时长统计 |
| **工作区** | 多标签页（未保存 / 只读 / 文本转换 / 已保存状态点，标签栏横向滚动、中键关闭与完整右键菜单：关闭左/右/其他/已保存/全部）；左侧活动栏与可拖拽侧栏；舒展层级目录树（右键新建/重命名/移入回收站/资源管理器定位/默认程序打开）与实时筛选；实时文档大纲跳转；文件夹全文检索（自动跳过二进制） |
| **大文件与格式** | 512 KB–256 MiB 256 KB 流式编辑（2 MiB 以上 Rope 直存、多标签 512 MiB 编辑软预算、超限或 >256 MiB 回退只读）；零拷贝 mmap（Windows `CreateFileMappingW` + 稀疏行索引 + `uniform_list` 双轴虚拟滚动）；分块原子保存与外部改动检测；WPS / Office / ODF / OFD / RTF 纯文本直读；PDF/二进制安全卡片与虚拟化十六进制查看；UTF-8 / UTF-8 BOM / UTF-16 LE/BE / GB18030；保留 CRLF/LF |
| **外观与主题** | 4×2 明暗配色（翡翠绿 Emerald、极简黑白 Mono、护眼纸感 Solarized、暗夜紫粉 Dracula）；可选液态玻璃外壳；中/英双语实时切换 |
| **编辑器与工具** | 光标向下查找替换（`F3` / `Shift+F3`、跨 5,000 条窗口导航、替换不自我匹配）、可取消异步自动换行、长行窗口化渲染、专注模式、导出独立 HTML、可自定义快捷键、拖放文件打开、内置写作指南（`--sample`）、应用内自动更新（原生 WinHTTP + SHA-256 校验，支持安装版与便携版升级） |
| **渲染与性能** | GPUI + Direct3D 11；syntect 语法高亮；DirectWrite 2D 对称抗锯齿与中文字体回退；最小化时 DXGI 显存回收 |

## Markdown 视图模式

| 模式 | 说明 |
| --- | --- |
| **即时（Live）** | Typora 风格块级即时渲染。点击任意段落、标题、表格或代码块即可原地编辑，按 `Esc` 返回渲染态；支持 YAML Frontmatter 卡片、本地相对路径图片与可点击任务列表复选框（写回源文件）。 |
| **分栏（Split）** | 左侧语法高亮源码，右侧实时渲染预览。 |
| **阅读（Read）** | 居中阅读纸面，支持划词复制与任务复选框交互。 |
| **源码（Source）** | 纯文本 / 代码编辑器，syntect 语法高亮。 |

## 外观、主题与设置

- **4×2 明暗配色**：翡翠绿（Emerald）、极简黑白（Mono）、护眼纸感（Solarized）、暗夜紫粉（Dracula），每套主题均支持浅色 / 暗色切换。
- **液态玻璃外壳（Liquid Glass Shell）**：在「设置 → 外观与主题」中开关。开启后标题栏与侧栏启用半透明玻璃与双角环境光晕，正文画布始终保持不透明、清晰可读。
- **文字渲染与动效**：文字渲染可选柔和灰度 / 锐利次像素；界面动效可选跟随系统 / 流畅弹簧 / 减少动效。
- **排版与编辑参数**：阅读字号、源码字号、阅读最大宽度、Markdown 默认模式、自动换行、源码模式显示行号。
- **自定义快捷键**：在「设置 → 快捷键」中点击组合键输入框并直接按下新按键，即可录制修改 20 项核心快捷键；冲突与系统保留键实时校验，支持单项重置与一键恢复默认，修改后自动写入 `settings.json`。
- **应用内自动更新**：默认在启动 3 秒后静默检查 GitHub Releases 新版本（仅在有更新时于状态栏右下角提示），可在「设置 → 语言与通用」中开关或手动检查，也可按 `Ctrl+Shift+U` 触发。基于延迟加载的原生 WinHTTP（零第三方网络依赖），下载后对照 `SHA256SUMS.txt` 校验 SHA-256，并在退出前保护未保存文档；安装版启动新版安装向导，默认选中当前程序所在目录并允许更改，便携版替换程序并保留 `NibData/` 后自动重启。设置环境变量 `NIB_NO_UPDATE_CHECK=1` 可临时禁用启动检查。
- **语言与持久化**：简体中文（`zh-CN`）与 English（`en-US`）实时切换；设置与会话以原子写入的 JSON 保存。便携模式保存在程序旁的 `NibData/`，默认路径为 `%APPDATA%\Nib-v2`，无 `APPDATA` 时回退到 `~/.config/nib-v2`。

## 工作区与大文件

- 多标签页显示未保存 / 只读 / 已保存状态点；标题栏标签栏支持底部细水平滚动条与鼠标滚轮横向滚动，中键可直接关闭标签，标签溢出时右侧新建 / 打开按钮与窗口控制区保持锁定、不被挤压或丢失。
- 左侧活动栏提供文件树、文档大纲与文件夹搜索；侧栏可拖拽调整宽度，文件树支持实时筛选。
- 文档大纲随编辑实时更新，点击标题即可跳转；文件夹全文检索可直接定位命中位置。
- **流式编辑与本地保护**：512 KB–256 MiB 文本走 256 KB 分块流式加载，首块即刻可看可滚；2 MiB 以上由编辑器 Rope 单份承载（不常驻第二份整篇 `String`），加载中输入与撤销正常保留，后台分块静默追加。加载未完成、中途取消或后段检测到二进制时禁止直接覆盖原文件，可另存为新文件；保存前及临时文件落盘替换原文件前都会核对磁盘大小与修改时间，避免覆盖其他程序刚写入的内容。大文本后台按块编码原子写入，保存期间继续编辑也不会被误标为已保存。
- **只读回退与软预算**：多个可编辑标签合计占用达到 512 MiB 软预算后，新打开的大文件自动以只读零拷贝 mmap 模式打开并给出提示；超过 256 MiB 的文件也默认走该 mmap 通道（现有标签不会被强行挤掉）。
- **超长行与自动换行**：移植 Portix 4.0 系列的 `gpui-base` 编辑器补丁：未开启换行时采用恒等映射（不为数百万行预建折行树）、撤销栈 32 MiB 字节上限、超长单行窗口化塑形（上限 32 KiB 硬切分，中文与 Tab 精确定位）、中文回退字体实测字宽与两级行宽缓存（拖拽停顿超过 160 ms 不回弹）。状态栏与 Markdown 源码工具栏提供常驻**「自动换行」开关按钮**（快捷键 `Alt+Z`），按当前标签即时开关；大于 16 MiB 默认不自动开启，点按钮即可强制开启；后台建树前一次性预热常用中英文标点字宽（`“”`、`—`、`…` 等不再落入 UI 线程慢速回退），构建期间显示旋转动画与进度条，可随时取消并自动保留阅读锚点。
- **光标向下查找替换（WPS 习惯）**：`Ctrl+F` 自动带入选中的单行词并从当前光标/选区往下找；输入时即时定位光标后首个匹配；`Enter` / `Shift+Enter`、上下按钮或编辑器内的 `F3` / `Shift+F3` 均相对当前光标或当前匹配严格向前/向后跳，到文件末尾循环，手动点击别处后再按 `F3` 从新光标继续。大文件分块后台扫描，保留 5,000 条窗口 + 检查点导航，支持跨窗口上下翻找、Unicode 大小写折叠（含希腊 σ/ς、İ、ẞ）及一次遍历的全部替换（超过 256 MiB 拒绝并提示）。
- 完整支持 UTF-8、UTF-8 BOM、UTF-16 LE/BE、GB18030 编码检测，新建文件默认 CRLF 行尾并保留原文件行尾风格；点击右下角状态栏的编码 / 换行徽章可切换保存编码（UTF-8、UTF-8 BOM、GBK(ANSI)、GB18030、UTF-16 LE）与换行符（CRLF / LF）。若文档含目标编码无法表示的字符（如 emoji 或生僻字），保存会直接拦截并提示，绝不静默变成问号损坏内容。
- **记事本式快捷操作**：`F5` 在光标处插入当前日期时间（格式 `HH:mm yyyy/M/d`，支持 `Ctrl+Z` 撤销），`Ctrl+G` 按行号或 `行:列` 跳转（支持普通文本和只读大文件）。
- **资源管理器右键菜单与单窗口标签复用**：安装包默认在文件右键菜单加入「用 Nib 打开」并加入「打开方式」候选（仅写当前用户注册表 `HKCU`，无需管理员权限，安装向导可勾选/取消，卸载时自动清理；也可在「设置 → 语言与通用」随时开关）。当已有 Nib 窗口运行时，再次通过右键菜单或双击文件路径启动 Nib，会把文件直接送到已有窗口的新标签页中打开并置顶窗口，而不是弹出一堆独立窗口（用文件夹路径作为参数启动或设 `NIB_DISABLE_SINGLE_INSTANCE=1` 仍可独立开新窗口）。
- 支持专注模式（`Ctrl+Shift+Z`）、文档内查找与替换（`Ctrl+F`）、导出独立 HTML、拖放文件打开，以及通过 `--sample` 打开内置写作指南。

## 技术架构

- **语言与运行时**：Rust（Edition 2024）+ GPUI（`gpui 0.3` / `gpui-component 1.0`），Direct3D 11 原生 GPU 渲染，无 Electron、无 WebView。
- **语法高亮与折叠**：`syntect` + `two-face` 覆盖约 200 种语言（含 Markdown、Rust、JavaScript、TypeScript、TSX、Python、TOML、YAML、C、C++、Bash、HTML、CSS、SQL、Go、Diff 等）；Nib 内置每 64 行检查点增量解析、结构化折叠（Markdown frontmatter / 标题 / 代码围栏、Python / YAML 缩进、注释与 Rust 生命周期感知大括号折叠）及轻量字符串/注释上下文判定。
- **本地大文件编辑器补丁**（`vendor/gpui-base`）：基于 `gpui-base 1.0.0`（Apache-2.0），合入 Portix 4.0.0–4.0.2 的 5 组编辑器补丁（MIT，`vendor/gpui-base/LICENSE-PORTIX-MIT`）及 Nib 专用的 Rope 快照安装接口。
- **Windows 底层补丁**：
  - `vendor/gpui_platform_windows`：DirectWrite 2D 对称抗锯齿、ClearType 对比度钳制、现代中文字体回退链、保留 500/600 字重。
  - `vendor/gpui_renderer_d3d11`：最小化时 DXGI 显存回收。

## 快捷键

| 操作 | 快捷键 |
| --- | --- |
| 新建 / 打开 / 保存 / 另存为 | `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` |
| 关闭当前标签 | `Ctrl+W` |
| 文档内查找与替换 | `Ctrl+F` |
| 循环切换即时 / 分栏 / 阅读 / 源码模式 | `Ctrl+/` |
| 切换专注模式 | `Ctrl+Shift+Z` |
| 切换浅色 / 暗色主题 | `Ctrl+Shift+D` |
| 展开 / 收起左侧边栏 | `Ctrl+Shift+B` |
| 打开设置 | `Ctrl+,` |
| 检查更新 | `Ctrl+Shift+U` |
| 导出独立 HTML | `Ctrl+Shift+E` |
| Markdown 加粗 / 斜体 | `Ctrl+B` / `Ctrl+I` |
| 切换一 / 二 / 三级标题 | `Ctrl+1` / `Ctrl+2` / `Ctrl+3` |
| 向下 / 向上查找下一个匹配（保持正文焦点） | `F3` / `Shift+F3` |
| 查找框内向下 / 向上查找 | `Enter` / `Shift+Enter` |
| 跳转到指定行（支持 `行:列`） | `Ctrl+G` |
| 插入当前日期和时间（记事本格式） | `F5` |
| 切换当前标签自动换行（固定键） | `Alt+Z` |
| 关闭弹窗 / 关闭查找 / 提交当前编辑块 / 退出专注模式 | `Esc` |

> 以上 20 项组合键均可在「设置 → 快捷键」中自定义；`Esc`、查找键 `F3` / `Shift+F3` 与换行键 `Alt+Z` 为固定行为键。

## 从源码构建

### 环境要求

- Windows 11 x64
- Rust（Edition 2024，最低版本见 `Cargo.toml` 中的 `rust-version`）
- Visual Studio 2022 Build Tools，勾选「使用 C++ 的桌面开发」与 Windows SDK

### 开发运行

```powershell
cargo run -p nib-desktop

# 打开内置写作指南
cargo run -p nib-desktop -- --sample

# 打开欢迎页
cargo run -p nib-desktop -- --welcome

# 直接打开文件或目录
cargo run -p nib-desktop -- D:\path\to\notes.md
cargo run -p nib-desktop -- D:\path\to\notes
```

### 发布构建

```powershell
cargo build -p nib-desktop --release
cargo build -p nib-desktop --profile dist
```

构建产物为 `target\release\Nib.exe`（`release`）或 `target\dist\Nib.exe`（`dist`）。

### 校验与测试

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## 项目结构

| 路径 | 内容 |
| --- | --- |
| `crates/nib-core/` | 核心文本缓冲区、位置/行索引等底层结构 |
| `crates/nib-app-core/` | 文档加载与编码检测、>256 MiB 或超预算文件的 mmap 只读引擎、分块原子保存、目录树与文件夹搜索、设置与会话持久化、原生 WinHTTP 应用内自更新器 |
| `crates/nib-markdown/` | Markdown 块切分、大纲提取、字数/阅读时长统计、任务复选框写回、独立 HTML 导出 |
| `crates/nib-ui-kit/` | 设计 token、4×2 主题与液态玻璃调色板、品牌标识、图标、动效、中英文 i18n |
| `crates/nib-ui/` | GPUI 主工作台（标题栏、活动栏、侧栏、欢迎页、即时/分栏/阅读/源码与大文件视图、设置弹窗、状态栏） |
| `crates/nib-desktop/` | 桌面可执行入口、内嵌字体（JetBrains Mono）与图标资源打包 |
| `vendor/` | Windows 平台与 D3D11 渲染最小补丁（`gpui_platform_windows`、`gpui_renderer_d3d11`、`gpui-base` 编辑器补丁） |

## 文档

### 历史文档（v0.1.x Win32/Direct2D 归档）

> 以下文档记录 Nib v0.1.x（Win32 + Direct2D + DirectWrite + TSF 运行时）的设计决策、里程碑报告与实测数据，仅作历史归档，不代表 v0.2.0 的 GPUI 架构与当前能力。

- [M0：渲染运行时决策](docs/m0-spike.md)
- [M1：编辑与大文件](docs/m1-report.md)
- [M2：多文档与编辑体验](docs/m2-report.md)
- [M3：语法与主题](docs/m3-report.md)
- [M4：打磨与发布](docs/m4-report.md)
- [UI 审核与截图证据](docs/ui-review.md)
- [已知缺口与实测归档](docs/known-gaps.md)

## 已知限制

- 当前主要面向 Windows 11；尚未在 Windows 10 与全新机器上完成全面验证。
- 超过 256 MiB 或触发 512 MiB 多标签编辑软预算的文件以只读 mmap 模式打开，暂不提供手动解除只读的入口；大于 32 MiB 的源文件暂不渲染 Markdown 预览（自动保持源码模式）。
- 尚未提供插件系统、多窗口、拆分编辑与完整无障碍树。
- 液态玻璃外壳仅作用于标题栏与侧栏等外壳区域，正文画布始终保持不透明。

## 参与贡献

Issues 和 PR 都欢迎。提交前请运行：

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## 许可证

以 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE) 双许可发布，任选其一。

*Nib —— 用 Rust 写给 Windows 的一支笔。*
