# Nib M0 技术验证报告

日期：2026-11-30  
结论：**NO-GO。当前 Slint 1.19.1 + femtovg 组合不进入 M1。**

M0 已搭出完整可交互的编辑器外壳，并验证了百万行虚拟视口、真实文本输入、
微软拼音链路、亮暗主题和三档截图。视觉骨架可以继续作为设计基线，但 IME
组合文本、启动时间、空载内存、按键延迟和滚动帧间隔均未达到产品硬指标。

## 1. 环境与构建

| 项目 | 值 |
|---|---|
| 系统 | Windows 11 26200 |
| 屏幕 | 1920 x 1200，系统缩放 150% |
| GPU | Intel UHD |
| Rust | stable，edition 2021 |
| UI | Slint `~1.19.1`，`backend-winit` + `renderer-femtovg` |
| 构建 | `cargo build -p nib-app --release` |
| 二进制 | `target/release/nib-app.exe`，9,506,816 B（9.07 MiB / 9.51 MB） |
| 安装包 | 未制作，`<= 20 MB` 尚未验证 |

测量在一台有其他应用运行的共享笔记本桌面上完成，不是干净的基准机。
所有性能数字均为 release 构建；截图使用 Slint `take_snapshot()`。

## 2. 已实现范围

代码结构：

```text
Cargo.toml
crates/nib-core/      Buffer、行索引、字符/位置换算、benchmark
crates/nib-syntax/    M0 占位，尚未接 tree-sitter
crates/nib-ui/        Slint 组件、视口、输入桥、主题、探针
crates/nib-app/       Windows 入口、状态、快捷键与测量参数
ui/tokens.slint       颜色/间距/圆角/字号/动效唯一来源
ui/main.slint         外壳组装
ui/components/        title/activity/sidebar/tab/editor/find/status/icon
scripts/              capture.ps1、measure.ps1、ui_check.py
docs/                 本报告、视觉清单、已知缺口、原始指标与截图
```

可操作功能：

- 36 px frameless 标题栏、44 px 活动栏、248 px 侧栏、28 px 标签、
  48 px 行号列、28 px 状态栏，以及查找浮层。
- 标签切换、侧栏折叠、最大化/还原/关闭、设置项切换亮暗主题。
- 真实 `TextInput` 编辑当前行；不是静态截图。
- 1,000,000 行合成文档，固定 64 行视口；每一帧只更新可视行。
- 微软拼音候选窗、组合、退格、提交和焦点保持均已实测。
- `--probe=shell|virtual|keyboard|capture` 测量/截图入口。

### 44 px 活动栏

- `Theme.activity-width` 固定为 `44px`，按钮 `32 x 32`，图标 `16px`，
  描边 `1.5px`，选中底色使用 `Theme.select`。
- 选中标记是活动栏最左侧 `Theme.hairline` 宽、`20px` 高的品牌绿竖线，
  不再叠加大色块。
- 设置按钮固定在底部，并用 `Theme.edge-soft` 细线分隔。

### 1 px 细线

- 唯一 token 为 `Theme.hairline: 1px / scale`，所有分隔线通过
  `ui/components/hairline.slint` 绘制，不在组件中散落线宽字面量。
- 100% 和 125% 的 36 个采样边界均为恰好 1 个物理像素。
- 150% 时每个主题有 3 条边界被栅格化为 2 个同色物理像素：活动栏右边、
  侧栏右边、状态栏上边；标题栏、标签栏和行号分隔仍为 1 px。
- 这些 2 px 边界是同色的清晰像素，不是发灰的混合像素，但不满足“任意
  DPI 下都是 1 个物理像素”的严格目标。

## 3. 性能结果

### 3.1 硬指标

最终二进制测量文件：`docs/metrics/m0-measure.json`  
键盘最终样本：`docs/metrics/keyboard-release-final.json`

| 指标 | 目标 | 最终实测 | 结论 |
|---|---:|---:|---|
| 冷启动到首帧，p50 | <= 200 ms | **1,172 ms** | 失败，5.9x |
| 冷启动到首帧，p95 | <= 200 ms | **2,084 ms** | 失败，10.4x |
| 空载 Working Set | <= 60 MB | **175.4–175.8 MB** | 失败，约 2.9x |
| 空载 Private | 参考值 | **91.5–91.7 MB** | 高于全额目标 |
| 按键到下一帧，p50 | — | **20.082 ms** | 超过 16 ms |
| 按键到下一帧，p95 | <= 16 ms | **74.869 ms** | 失败，4.7x |
| 按键到下一帧，max | — | **234.888 ms** | 明显卡顿 |
| 1M 行滚动帧间隔，p50 | 60 Hz | **16.803 ms** | 临界 |
| 1M 行滚动帧间隔，p95 | 流畅 | **26.807 ms** | 失败 |
| 1M 行滚动帧间隔，p99 | — | **35.747 ms** | 失败 |
| 1M 行滚动帧间隔，max | — | **202.537 ms** | 可见长帧 |
| 100 MB 打开 / 首屏 | 1.5 s / 300 ms | 未测 | M1 验收项 |
| 安装包 | <= 20 MB | 未制作 | 无法验收 |

冷启动 10 次原始值：`2084, 1149, 1429, 1231, 1269, 1172, 1111, 1261, 1098, 1104 ms`。
较早一次同机 release 测量为 p50 `963 ms`、p95 `1,444 ms`，存档于
`docs/metrics/m0-measure-earlier.json`；不同轮次有波动，但都远离 200 ms。

空载内存取启动后 8 秒的三次采样。Working Set 几乎不波动，排除了单次
瞬时峰值的解释。

### 3.2 滚动与虚拟化

- 1M 行自动滚动运行 10 秒，共 533 个帧间隔。
- 每 tick 只抓取 64 行；10 秒累计 `34,176` 次行抓取。
  `533 x 64 + 64 = 34,176`，说明没有把百万行灌入 UI 模型。
- 虚拟模式空载 2 秒为 p50 `17.899 ms`、p95 `34.888 ms`、max `319.928 ms`。
- 核心视口操作不是主要瓶颈，长帧来自 Slint/winit/femtovg 的提交与合成路径。

### 3.3 按键探针方法

键盘样本为 45 个独立事件：44 个内容键加一次 Shift。每次按键间隔 0.5 秒，
避免 Windows/自动化层合并事件；计时从 Slint `key-pressed` 回调到下一次
`AfterRendering`。这是“孤立按键”的较有利条件，仍得到 p95 `74.869 ms`。

较早样本为 47 个事件、p95 `51.558 ms`，仍超目标 3.2 倍。两次结果方向一致，
不是一次异常调度。较早原始数据：`docs/metrics/keyboard-release-earlier.json`。

### 3.4 核心 benchmark

| 路径 | 实测 |
|---|---:|
| `Buffer::line_text(50k)` | 391.18–446.39 ns |
| `position_to_char(50k)` | 107.69–111.11 ns |
| 视口单行滚动、64 行模型 | 10.952–11.371 µs |

Buffer 和视口 API 的微基准仍有余量；问题不在 Rust 数据层，而在 UI 运行时、
文本绘制和窗口呈现。视口 benchmark 相对本机基线回退约 5.7%，低于 10%
的回退门槛；另外两项分别改善约 11.8% 和 27.2%。

## 4. 视觉验收

官方截图由最终二进制重拍：

- `docs/ui/nib-light-100.png`
- `docs/ui/nib-light-125.png`
- `docs/ui/nib-light-150.png`
- `docs/ui/nib-dark-100.png`
- `docs/ui/nib-dark-125.png`
- `docs/ui/nib-dark-150.png`
- 并排参考：`docs/ui/portix-vs-nib-light.png`

`python scripts/ui_check.py` 检查六个文件、36 个边界，全部为清晰纯色线；
结果写入 `docs/ui/ui-check.json`。截图使用 `SLINT_SCALE_FACTOR=1.0/1.25/1.5`，
没有改变 Windows 系统显示缩放。

与 Portix 对照后：

- 白底、近白 chrome、浅绿 hover、深祖母绿强调色和细线层次一致。
- 44 px 活动栏、36 px 标题栏、28 px 标签/状态栏的密度接近参考。
- 绿色只来自 `brand`/`select`：活动栏标记、活动标签边框、当前行和选中文件
  的浅底；没有大面积强调色块。
- 编辑区留白明显多于 Portix，这是因为 Portix 参考图中心是连接卡片，
  Nib 是文本编辑器骨架；没有照搬卡片布局。
- 暗色使用独立色值，不是浅色简单反色。

未自动捕获或未完成的视觉项：

- 标题栏按钮 hover、关闭按钮 danger hover 只做了源码复核。
- 标题栏拖动和侧栏拖拽调宽未在最终自动化中重放。
- Windows 11 Snap Layouts 悬浮按钮不可用，见第 6 节。

## 5. 中文 IME

已通过：

- 微软拼音候选窗出现在光标附近，并随活动行移动。
- `nihao` 被识别为组合输入。
- Backspace 修改组合串。
- Space 提交为 `你哈` 或候选词。
- 失焦后已提交文本保留。

未通过：

- **组合中的拼音/预编辑文本没有内联显示在编辑器行内。**
- 用户只能看系统候选窗，编辑行本身不呈现 composition，不能算完整 IME。

证据：`docs/ui/ime-candidate-1.png`、`docs/ui/ime-preedit-missing-inline.png`。
这是 M0 的一票否决项：即使性能修好，当前 Slint 文本输入路径也不能直接作为
Notepad++ 替代品的输入基础。

## 6. 平台与渲染差异

- Slint 1.19 没有向应用暴露 frameless 标题栏所需的
  `WM_NCHITTEST` / `HTMAXBUTTON` 协作，因此 Windows 11 Snap Layouts
  悬浮按钮不可用。最大化/还原本身正常。
- 外框圆角和阴影依赖 DWM 默认行为；尚未在干净 Windows 10 机器复核。
- M0 只编辑当前单行；选区、复制粘贴、撤销重做和多行编辑属于 M1。
- 超长行只做水平裁剪，尚未实现按视口水平切片。
- 无障碍树会把侧栏筛选框报告为焦点元素，而实际光标在编辑器；
  这需要 M1 的无障碍桥修正。

## 7. 工程门禁

最终代码检查：

- `cargo fmt --all -- --check`：通过。
- `cargo clippy --workspace --all-targets -- -D warnings`：通过。
- `cargo test --workspace`：10/10 通过。
- `cargo bench -p nib-core`、`cargo bench -p nib-ui`：正常完成，数据见 3.4。
- Release 构建成功。持久构建警告：`<easing>` 公共 token 未被 Slint 暴露；
  构建不失败，动效 token 已暂存。

## 8. 替代方案对比

以下方案均未在 M0 中实测，不能把“预计”写成“已解决”。
Electron/Tauri/WebView 被项目约束禁止，不列入候选。

| 方案 | 可能收益 | 主要风险 | 状态 |
|---|---|---|---|
| Slint + 自绘 Windows IME/预编辑浮层 | 保留现有视觉与组件；可尝试绕过内联预编辑缺陷 | 需要拿到 composition/caret 矩形并与系统候选窗同步；仍不解决启动、RSS、帧间隔 | 未实测 |
| Slint + software renderer spike | 验证是否绕开 femtovg 的合成长帧 | 文本质量和滚动性能未知；IME 缺陷仍在 | 未实测 |
| Rust `winit` + Skia/softbuffer，自建文本、IME、无障碍 | 对渲染和输入拥有完整控制；核心保持可移植 | 工作量大；IME、DPI、无障碍都需自己证明 | 未实测 |
| 原生 Win32 + Direct2D/DirectWrite | 最贴合 Windows 文本、IME、DPI 和无障碍 | Windows 外壳绑定更强；跨平台内核需分层 | 未实测 |

建议先做两个互相独立的 1–3 天 spike，不进入 M1：

1. 在 Slint 上验证“内联预编辑 + 候选窗 + 光标矩形”能否闭环，
   同时给出启动和 RSS 的优化上限。
2. 在 `winit + Skia` 或 `Win32 + D2D/DWrite` 上验证同一组硬指标。

## 9. 决策

**M0 NO-GO。停止在 Slint 1.19.1 + femtovg 上继续开发 M1。**

重新开启实现前，替代栈必须同时证明：

- 中文内联预编辑可见，候选窗、组合、退格、提交、失焦完整。
- 冷启动到首帧 p95 `<= 200 ms`。
- 空载 Working Set `<= 60 MB`。
- 按键到重绘 p95 `<= 16 ms`。
- 1M 行滚动无明显长帧。
- 100/125/150% 下细线清晰且不会出现不可解释的 2 px 边界。

M0 的视觉 token、组件拆分、Buffer/视口边界和测量脚本可复用；当前 UI 运行时
本身不作为 M1 的继续基础。
