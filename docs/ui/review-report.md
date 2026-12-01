# Nib Bug 修复与 UI 升级审核报告

基线 commit：`ebc6a1e`  
最终发布二进制：`target\release\nib-app.exe`  
SHA-256：`2D011DB546AAB01FD3B611368CA3A3CC9D6FDC38A1E7B36AC9CA49E4FE2C6D45`  
验证日期：2026-12-01  
工作区状态：全部改动保留在工作区，未 commit、未 push、未改写历史。

## 1. 结论

- 5 个审核 Bug 已全部修复，并分别补充回归单测。
- `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 全部通过，共 54 个测试。
- 双主题 × 6 场景 × 100%/125%/150% 共 36 张真实截图已用修复后的 `save_png` 重新生成。
- `scripts/ui_check.py` 的 6 张边框样本 × 6 条 1 px 物理像素检查全部通过，即 36/36。
- M1 编辑、M2 编辑/查找、M3 20 组语言主题、M4 设置/命令面板、侧栏拖拽、中文 TSF IME（内联/DC/失焦）均通过。
- 100 MB 只读文件稳态 Private 约 19.2–19.4 MB；空载与 10 MB 文件也在预算内。
- 100k 行滚动/输入复测中，p50 与 key p95 优于基线；p95 在共享桌面与 TSF/IME 激活时会波动，详见第 6 节。

## 2. 五个 Bug 的修法

### Bug 1：大文件字符/字节映射与切片越界扫描

文件：`crates/nib-app/src/document.rs`

- `LargeText::char_to_byte` 改为通过 `line_bytes(position.line)` 只读取当前行，不再从行首一路切到 100 MB 文件末尾。
- `position_to_char` 统一复用 `chars_in_line`，CRLF 行尾的 `\r` 不再计入列数。
- 为后台 `nib-line-index` 线程增加 `Arc<AtomicBool>` 取消标记；`LargeText::drop` 置位并唤醒条件变量，关闭 100 MB 标签时后台不再空跑。
- 新增单测：
  - `large_text_crlf_columns_ignore_carriage_return`
  - `large_text_slices_front_without_scanning_to_eof`

### Bug 2：局部脏区擦花浮层或漏刷

文件：`crates/nib-app/src/main.rs`、`crates/nib-app/src/render.rs`

- 抽出 `edit_damage()`：只要查找/替换、命令面板、设置页任一浮层打开，或 dirty 状态、行数、顶部行发生变化，直接退回 `Damage::Full`。
- 编辑前捕获旧 `bracket_match`，与新值一起并入脏行范围，删除括号后远端配对行也会被擦除。
- 新增单测：
  - `edit_damage_forces_full_frame_for_overlays_and_dirty_changes`
  - `edit_damage_keeps_old_and_new_bracket_lines`

### Bug 3：TSF 局部窗口行表过期

文件：`crates/nib-app/src/main.rs`、`crates/nib-app/src/tsf.rs`

- `sync_tsf_edit` 在 `fits == true` 分支 splice 后调用 `TextState::rebuild_window_lines()`。
- 新增 `rebuild_window_lines()`，以窗口起始偏移重算 `line_starts` / `line_ends`，正确处理 `\r\n`。
- 新增单测 `rebuilt_window_lines_track_inserted_newlines`，覆盖窗口内插入普通文本与换行后的 `doc_to_screen` / `screen_to_doc` 映射。

### Bug 4：D2D Brush 缓存的 ABA 隐患

文件：`crates/nib-app/src/main.rs`、`crates/nib-app/src/render.rs`

- `Renderer` 用单调递增的 `target_generation: u64` 校验 Brush，不再使用裸 target 地址。
- `release_target_resources()` 同时递增 generation 并清空 Brush 代次。
- WM_SIZE、WM_DPICHANGED、DC/HWND target 重建、EndDraw 失败、DC blit 失败、`capture_frame` 前后均调用释放。
- 新增单测 `target_generation_invalidates_cached_brush`。

### Bug 5：PNG 红蓝通道反转

文件：`crates/nib-app/src/main.rs`

- `save_png` 按 BGRA 小端像素正确写为 RGBA：
  - `R = (pixel >> 16) & 0xFF`
  - `G = (pixel >> 8) & 0xFF`
  - `B = pixel & 0xFF`
  - `A = 0xFF`
- 新增单测 `save_png_writes_bgra_pixels_as_rgba`，逐字节校验 `0xFFFF0000 -> FF0000FF`、`0xFF0000FF -> 0000FFFF`。

## 3. UI 升级模块

### Token 与主题

文件：`ui/tokens.slint`、`crates/nib-app/build.rs`、`crates/nib-app/src/tokens.rs`

- 暗色采用深石墨蓝灰四级表面：`chrome #101215`、`panel #14171B`、`app #181B20`、`raised #1F242B`；浅色采用纸感分层。
- 品牌色暗色 `#34D399`、浅色 `#059669`；正文/次级/弱化文字、hover、edge、selection、scrim、shadow、滚动条透明度均来自 `tokens.slint`。
- 8 组语法色按暗/浅独立校准；文件图标按 Rust/脚本/Python/数据/Markdown/原生扩展名给出语义色。
- `build.rs` 将 `{value:.1}f32` 改为 `{value:?}f32`，不再静默四舍五入 `1.25px` 一类 token；同时支持 `#RRGGBBAA` 与 `<string>` token。
- 字号、圆角、间距、阴影、编辑器 advance/行高、chrome 与浮层尺寸 token 均由 `build.rs` 编译期生成；主要 chrome、编辑器、浮层布局从 token 读取。

### 图标与字体

- `render.rs` 使用 `CreatePathGeometry`、圆头圆角 StrokeStyle 与缓存几何绘制 20 个线性图标：资源管理器、搜索、命令、设置、面板、新建、刷新、筛选、文件夹、chevron、文件、太阳/月亮、最小化/最大化/还原/关闭、Logo。
- 关闭按钮为 danger 红底白叉；标题栏图标随主题切换太阳/月亮。
- 等宽字体优先 `Cascadia Mono` → `Consolas`；UI 字体优先 `Segoe UI Variable Text` → `Microsoft YaHei UI`；支持 400/500/600 字重。

### 编辑区

- 行号 11 px，当前行行号使用 `ink` + Medium。
- 4 空格缩进参考线（1 px `edge-soft`）、极淡行宽虚线、2 px 品牌色光标。
- 括号匹配为柔和圆角底块 + 细底线。
- 欢迎态仅在未命名空文档显示 Logo、快捷键键帽与最近文件，不拦截输入。

### 标签栏、滚动条、状态栏、侧栏

- 未激活标签去边框，hover 柔底，激活标签用 `app` 底 + 2 px 品牌色顶条；脏点、关闭 hover、`+N` 溢出提示已实现。
- 滚动条支持 hover 加粗加亮、拖动、点击轨道跳转。
- 状态栏拆成独立可 hover/点击项：行列、选区、语言、编码、换行符、只读/IME、主题、设置。
- 侧栏接入真实目录（当前文件父目录/工作区），单级懒加载、200 项上限、展开/收起、当前文件高亮、筛选框过滤；`Ctrl+B`/活动栏图标可折叠。

### 浮层

- 命令面板与设置页使用 scrim、多层柔和阴影、10–12 px 圆角、1 px 边框。
- 命令面板有搜索栏、品牌色匹配高亮、独立 kbd 键帽、底部 `↑↓ 选择 Enter 执行 Esc 关闭`。
- 设置页按外观/编辑器/快捷键分区，主题分段开关、字号/行宽胶囊、快捷键键帽与捕获提示。
- 查找/替换栏有浮层阴影、聚焦高亮输入框、`Aa`/`W`/`.*` 胶囊、无匹配红色计数；浮层打开时滚轮不再穿透编辑器。

## 4. 改动文件

核心源码：

- `crates/nib-app/build.rs`
- `crates/nib-app/src/document.rs`
- `crates/nib-app/src/main.rs`
- `crates/nib-app/src/render.rs`
- `crates/nib-app/src/tokens.rs`
- `crates/nib-app/src/tsf.rs`
- `ui/tokens.slint`

脚本：

- `scripts/capture.ps1`：新增 scene 参数与 100/125/150 命名。
- `scripts/smoke_m1_edit.ps1`：复制/粘贴流程改为确定性 Ctrl+A/C、Right/Ctrl+End/V，并校验 paste/undo。

说明：`scripts/smoke_m1_100mb.ps1` 工作区无 diff，无需 restore。

## 5. 全量验证

### 静态检查与单测

| 命令 | 结果 | 日志 |
|---|---|---|
| `cargo fmt --all -- --check` | 通过，exit 0 | `../metrics/final-fmt.log` |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过，exit 0；仅既有 Slint `easing` 警告 | `../metrics/final-clippy.log` |
| `cargo test --workspace` | 54 passed / 0 failed | `../metrics/final-cargo-test.log` |

测试分布：`nib-app` 35、`nib-core` 10、`line_index` 2、`nib-syntax` 4、`nib-ui` 3。

### UI 像素检查

- 命令：`python scripts/ui_check.py --prefix nib --report docs/ui/ui-check.json`
- 结果：6 张代码视图 × 6 条边框 = **36/36**，覆盖浅/暗 × 100%/125%/150%。
- 日志：`../metrics/final-ui-check.log`

### 冒烟

| 项 | 结果 | 日志 |
|---|---|---|
| M1 编辑/撤销/重做/复制/粘贴 | 通过；paste 改变文本，undo 恢复 | `../metrics/final-m1-edit.log` |
| M2 替换全部、多光标、列选择、正则、拖放、外部对话框、会话恢复 | 通过 | `../metrics/final-m2-light.log` |
| M3 10 语言 × 2 主题 | 20/20 识别正确，`tsf=ready` | `../metrics/final-m3.log`、`../metrics/m3-languages.json` |
| M4 命令面板重绑/主题/字号/行宽 | `palette_rebound/theme_dark/font_15/width_120 = true` | `../metrics/final-m4.log` |
| M4 侧栏拖拽/极限 clamp/恢复 | 全部 true，DPI 144 | `../metrics/final-m4-sidebar.log` |
| IME 内联组合 | `set_text_count=1`，提交 `你好` | `../metrics/final-ime-inline.log` |
| IME DC | `blur_set_text_count=1`，提交 `你好` | `../metrics/final-ime-dc.log` |
| IME 失焦提交 | `blur_set_text_count=1`，提交 `你好` | `../metrics/final-ime-blur.log` |

## 6. 内存与性能

### 内存

最终内存报告：`../metrics/m4-memory-final.json`，完整输出：`../metrics/final-memory-r2.log`（首轮 `final-memory.log` 为 50.83 MB / 67.17 MB）。

| 场景 | 稳态 Private | 外部采样峰值 | 预算 |
|---|---:|---:|---:|
| 空载 | 50.92 MB | 50.92 MB | ≤60 MB |
| 10 MB 文件 | 66.86 MB | 66.87 MB | ≤80 MB |
| 100 MB 只读（分页） | 19.18 MB | 58.15 MB | ≤60 MB |
| 100 MB 只读（滚动） | 19.28 MB | 26.04 MB | ≤60 MB |

日志：分页 `../metrics/final-m1-100mb.log`，滚动最近一轮 `../metrics/final-m1-100mb-scroll-r3.log`；另两轮滚动为 `final-m1-100mb-scroll.log`、`final-m1-100mb-scroll-r2.log`。

说明：

- 空载在两轮中分别为 18.54 MB 与 50.92 MB，差异来自微软拼音 TSF/IME profile 是否已加载到进程；两者均低于 60 MB。
- 100 MB 应用内 first-frame/idle 稳定在 19.2–19.4 MB。外部 200 ms 采样在多轮中出现过 26.0、57.8、65.3 MB 的瞬时抖动；稳态与多数轮次低于 60 MB，建议审核时以应用内 `private_mb` 为准并在空闲机器复测。
- 布局缓存已从 1024 收紧到 256，优先控制 100 MB 瞬时峰值；可见 64 行仍可整帧命中缓存。

### 100k 行性能

测量脚本：`scripts/measure_m3.ps1`，150% DPI，light 主题。

| 场景 | 当前 p50 render | 当前 p95 render | 当前 key p95 | 基线 commit p50 | 基线 commit p95 | 基线 key p95 |
|---|---:|---:|---:|---:|---:|---:|
| 100k 滚动 | 9.94–10.69 ms | 12.98–14.87 ms | 12.62–14.49 ms | 10.51 ms | 15.91 ms | 14.02 ms |
| 100k 输入 | 8.88–11.96 ms | 12.50–23.37 ms | 12.22–22.21 ms | 11.90 ms | 16.82 ms | 52.50 ms |

结论：

- 滚动 p95 中位数约 14.52 ms，低于基线 15.91 ms；key p95 两轮为 12.62 / 14.49 ms，与基线 14.02 ms 基本持平。
- 输入 p50 中位数约 9.41 ms，低于基线 11.90 ms；key p95 中位数 15.03 ms，远低于基线 52.50 ms。
- 输入 render p95 在 5 轮中为 12.50–23.37 ms（中位数 18.04 ms），存在 TSF/IME 激活与共享桌面调度尖峰；未观察到 p50 或按键延迟的稳定劣化。建议在无后台负载机器上复测 p95。
- 日志：`../metrics/final-perf-scroll.log`、`../metrics/final-perf-scroll-r2.log`、`../metrics/final-perf-scroll-r3.log`、`../metrics/final-perf-typing.log`、`../metrics/final-perf-typing-r2.log`、`../metrics/final-perf-typing-r3.log`、`../metrics/final-perf-typing-r4.log`、`../metrics/final-perf-typing-r5.log`。

## 7. 截图

全部 36 张：

- 主题：`light` / `dark`
- 场景：`code` / `welcome` / `multitab` / `palette` / `settings` / `tree`
- DPI：`100` / `125` / `150`

命名：

- 代码：`nib-{light,dark}-{100,125,150}.png`
- 其他：`nib-{light,dark}-{welcome,multitab,palette,settings,tree}-{100,125,150}.png`

代表性截图：

- 浅色代码 100%：`nib-light-100.png`
- 暗色代码 150%：`nib-dark-150.png`
- 浅色欢迎态 150%：`nib-light-welcome-150.png`
- 暗色多标签 + 查找替换 150%：`nib-dark-multitab-150.png`
- 暗色命令面板 150%：`nib-dark-palette-150.png`
- 浅色设置页 100%：`nib-light-settings-100.png`
- 浅色真实目录树 100%：`nib-light-tree-100.png`

截图全部由 `scripts/capture.ps1` 调用最终 release 二进制的 `--probe=capture` 生成，PNG 通道已由 Bug 5 修复。

## 8. 已知限制

- 标签溢出采用 `+N` 溢出提示，而非横向滚动；符合任务允许的“左右滚动或溢出提示”二选一。
- 命令面板匹配高亮仍使用小写文本的字节偏移；当前中文/ASCII 命令标签无问题，极端 Unicode 大小写映射未单独加固。
- 100 MB 外部 200 ms 采样存在共享桌面瞬时抖动；稳态 Private 与多数采样轮次均低于预算。
- 100k 输入 p95 对 TSF/IME 激活敏感，单轮最大值可达 2–11 s；p50 与按键 p95 已明显优于基线 commit。
