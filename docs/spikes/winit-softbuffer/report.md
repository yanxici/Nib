# Nib M0.1 替代栈 Spike：winit + softbuffer

日期：2026-11-30  
结论：**NO-GO。winit 0.30.13 + softbuffer 0.4.8 不进入 M1。**

这是一次与 Slint 基线隔离的运行时验证，不是 M1 实现。它用同一组
`ui/tokens.slint` 设计 token 重画 M0 外壳，并实测启动、内存、虚拟滚动、
按键延迟、DPI 细线和微软拼音。视觉与按键延迟表现明显好于 Slint，
但启动、空载内存和 IME 内联预编辑三项硬门禁失败。

## 1. 结论摘要

| 门禁 | 目标 | 实测 | 结论 |
|---|---:|---:|---|
| 冷启动到首帧，p50 | <= 200 ms | **1,269 ms** | 失败，6.3x |
| 冷启动到首帧，p95 | <= 200 ms | **1,496 ms** | 失败，7.5x |
| 空载 Working Set | <= 60 MB | **93.5–94.1 MB** | 失败，约 1.56x |
| 空载 Private | 参考值 | **62.7–63.1 MB** | 高于全额目标 |
| 按键到下一次 present，p50 | — | **2.852–3.213 ms** | 通过 |
| 按键到下一次 present，p95 | <= 16 ms | **4.865–5.931 ms** | 通过 |
| 按键到下一次 present，max | — | **6.895–7.744 ms** | 通过 |
| 1M 行滚动帧间隔，p50 | 60 Hz | **6.803 ms** | 通过 |
| 1M 行滚动帧间隔，p95 | 60 Hz | **14.072 ms** | 通过 |
| 1M 行滚动帧间隔，p99 | 流畅 | **18.749 ms** | 超过 16 ms |
| 1M 行滚动帧间隔，max | 无可见长帧 | **100.121 ms** | 失败 |
| 100 / 125 / 150% 细线 | 1 个物理像素、清晰 | **36/36 个采样边界通过** | 通过 |
| 微软拼音内联预编辑 | 组合串显示在行内 | **`Preedit text=""`** | 失败，一票否决 |
| 候选窗、退格、提交、失焦 | 全部可用 | 候选窗跟随；退格、提交、失焦保留均通过 | 部分通过 |
| 安装包 | <= 20 MB | 未制作；release exe **0.79 MiB** | 未验收 |
| 10 MB / 100 MB 文件 | M1 门禁 | 未测 | 不在本 spike 范围 |

最终判断不是“性能接近、再优化即可”：冷启动和空载内存均以明显幅度失败，
并且 winit 的 Windows IME 路径没有拿到微软拼音的非空组合串。继续在此栈上
写 M1 会同时承担三个未闭环的运行时风险。

## 2. 环境

| 项目 | 值 |
|---|---|
| 系统 | Windows 11 26200 |
| 屏幕 | 1920 x 1200，系统缩放 150% |
| CPU / GPU | Intel Core i5-1340P / Intel UHD |
| Rust | stable，edition 2021 |
| 窗口/输入 | `winit 0.30.13` |
| 呈现 | `softbuffer 0.4.8`，CPU 像素缓冲 |
| 字体栅格 | `ab_glyph 0.2.32` |
| PNG 捕获 | `png 0.18.1`，仅探针使用 |
| 构建 | release，thin LTO，strip `symbols`，`panic=abort` |
| 二进制 | `target/spike-winit/release/nib-spike-winit.exe`，828,416 B |

测量发生在共享笔记本桌面，不是干净基准机。测试期间观察到系统 CPU 负载在
4%–62% 间波动，来源包括 `gameviewerserver`、Windows 搜索索引、DWM 和其他
桌面应用。冷启动失败幅度达到目标数倍，不能全部归因于负载；但绝对数值应
按共享环境解读。

## 3. 依赖与隔离

spike 位于 `spikes/nib-spike-winit`，自带 `[workspace]`，不改变根
Slint workspace 的成员或依赖。目标目录固定为 `target/spike-winit`。

新增依赖理由：

- `winit`：窗口、输入、DPI 和 IME 事件；验证自建 UI 运行时是否可行。
- `softbuffer`：直接写 CPU 像素缓冲，不引入 GPU 驱动或 WebView。
- `ab_glyph`：Segoe UI / Consolas / SimHei 的字形轮廓栅格与度量。
- `png`：离线截图与差异检查；生产构建可改成 feature 或移出主二进制。

没有 async runtime、GC、WebView、Electron 或 Tauri。颜色和尺寸没有复制，
`tokens.rs` 在编译期读取 `ui/tokens.slint`，与 Slint 基线共用唯一 token 源。

## 4. 实现范围

- 36 px frameless 标题栏、44 px 活动栏、248 px 侧栏、28 px 标签栏、
  48 px 行号列、28 px 状态栏和查找浮层。
- 64 行可视视口，数据源声明 1,000,000 行；每帧只取 64 行。
- 真实键入当前活动行；F12 保存 PNG 帧，Esc 或关闭按钮退出。
- 微软拼音候选窗、组合、退格、提交和失焦保持实测。
- 亮色/暗色，100%/125%/150% 离线缩放捕获。
- `scripts/ui_check.py` 共用，检查 6 张图、36 个边界。

这不是完整编辑器：选区、复制粘贴、撤销、文件 IO、语法高亮、菜单、
侧栏拖宽和无障碍都属于后续里程碑，不能由本 spike 宣称完成。

### 同步呈现

第一版在按键事件里调用 `request_redraw()`，44 键样本得到
p50 `13.726 ms`、p95 `28.713 ms`、max `32.905 ms`。改为在输入事件内
直接完成一次栅格化与 `present()` 后，两次 44 键样本分别得到：

- p50 `3.213 ms`、p95 `5.931 ms`、max `7.744 ms`
- p50 `2.852 ms`、p95 `4.865 ms`、max `6.895 ms`

这说明“输入事件同步呈现”是应当保留的设计，而不只是测量技巧。
按键样本由 CUA 以 500 ms 间隔注入 44 个独立内容键，计时从 winit
键盘回调到下一次 `present()` 返回。

## 5. 视觉结果

六张最终截图由最终 release 二进制重拍：

- `docs/spikes/winit-softbuffer/nib-light-100.png`
- `docs/spikes/winit-softbuffer/nib-light-125.png`
- `docs/spikes/winit-softbuffer/nib-light-150.png`
- `docs/spikes/winit-softbuffer/nib-dark-100.png`
- `docs/spikes/winit-softbuffer/nib-dark-125.png`
- `docs/spikes/winit-softbuffer/nib-dark-150.png`

`python scripts/ui_check.py --ui-dir docs/spikes/winit-softbuffer --report
docs/spikes/winit-softbuffer/ui-check.json` 的结果是 **36/36 个采样边界均为
1 个清晰物理像素**，包括 150% 下的活动栏右边界、侧栏右边界、行号分隔、
标题栏底线、标签栏底线和状态栏顶线。slint femtovg 在 150% 下出现的
2 个同色像素问题在此栅格路径中没有复现。

亮暗主题分别使用 token 中的独立色值；绿色仍只用于选中线、当前行、
活动标签边框和预编辑等克制位置。截图是离线缩放重渲染，不是修改 Windows
系统 DPI。标题栏 hover、关闭 danger hover、侧栏拖宽和 Snap Layouts
未在本次自动化中验收。

## 6. 启动

正式 10 次 release 启动到首帧：

`1496, 1370, 1441, 1456, 1254, 1209, 1249, 1241, 1269, 1275 ms`

- p50：`1,269 ms`
- p95：`1,496 ms`
- 目标：`<= 200 ms`

一次带阶段计时的运行（当时桌面负载约 61%，只用于定位，不作为正式 p95）：

| 阶段 | 距 `main()` 开始 |
|---|---:|
| 窗口创建完成 | 1,417.146 ms |
| softbuffer context 完成 | 2,302.720 ms |
| softbuffer surface 完成 | 2,307.794 ms |
| 字体加载完成 | 2,328.884 ms |
| 首次 buffer 取得 | 2,541.265 ms |
| 首次栅格化完成 | 2,549.214 ms |
| 首次 present 完成 | 2,551.835 ms |

字体解析只占约 21 ms。主要成本在 Win32 窗口创建和 softbuffer 初始化；
把文本或颜色画得更简单不会把启动拉回 200 ms。原始阶段数据在
`metrics/startup-phases.json`。

## 7. 空载内存

启动后 8 秒的三次连续采样：

| 样本 | Working Set | Private |
|---|---:|---:|
| 1 | 94.1 MB | 63.1 MB |
| 2 | 94.0 MB | 63.0 MB |
| 3 | 93.5 MB | 62.7 MB |

目标为空载 Working Set `<= 60 MB`，最终可复现值失败约 1.56x。
字体文件、1920 x 1080 物理像素缓冲和 softbuffer 持有量是待归因的主要
对象，但本 spike 没有做进一步堆/映射分解。

早期一轮曾记录 Working Set `46.8 MB` / Private `29.5 MB`；之后连续多轮
复测都在 `93–94 MB`。低值没有再次出现，因此不用于正式结论，也不把
它解释为通过。

## 8. 按键延迟

正式样本保存在：

- `metrics/keyboard-direct.json`
- `metrics/keyboard-direct-2.json`
- `metrics/keyboard-request-redraw.json`（优化前对照）

44 个独立键、500 ms 间隔、直接 present 的两次结果均低于 16 ms p95。
`request_redraw()` 版本 p95 为 `28.713 ms`，说明事件循环唤醒/重绘调度
本身会引入约两帧级抖动；同步呈现消除了这部分尾延迟。

该结果只证明当前单行外壳的输入到呈现路径。真实文档的编辑、布局、
选区、语法高亮和滚动组合仍需在 M1 重新验收。

## 9. 虚拟滚动

最终 10 秒自动滚动：

- 1,177 个帧间隔
- p50 `6.803 ms`
- p95 `14.072 ms`
- p99 `18.749 ms`
- max `100.121 ms`
- 行抓取 `75,392 = 1,177 x 64 + 64`

每帧只抓 64 行，确认没有把百万行文档灌进 UI。p95 已达到单帧 16 ms
预算，但出现一次 100 ms 长帧，p99 也超过 16 ms，因此“滚动不掉帧”
不能算完整通过。

较早一轮为 1,330 帧，p95 `12.086 ms`、max `49.786 ms`；方向一致，
长帧仍存在。2 秒虚拟空闲的 p50 `6.987 ms`、p95 `18.389 ms`、
max `27.925 ms`，也未达到严格的 60 Hz p95。

## 10. 中文 IME

### 已通过

- 微软拼音候选窗出现在插入点附近，并在点击另一行后跟随活动行。
- `nihao` 被识别为组合输入。
- Backspace 将组合串改为 `niha`，候选更新为“你哈”等。
- Space 提交中文，编辑器行内出现 `你哈`。
- 切换到其他窗口再回来，已提交文本仍保留。

### 失败

组合期间编辑器行内没有显示拼音。CUA 截图：

- `docs/spikes/winit-softbuffer/winit-ime-candidate.png`
- `docs/spikes/winit-softbuffer/winit-ime-backspace.png`
- `docs/spikes/winit-softbuffer/winit-ime-commit.png`

`metrics/ime-events.log` 记录了一个完整组合周期：

```text
27507.426 Enabled
27597.380 Preedit text="" cursor=None
27610.526 Commit text="你哈"
27629.255 Disabled
```

winit 的 Windows 后端通过 IMM32 的 `ImmGetCompositionStringW(GCS_COMPSTR)`
读取组合串。此环境下微软拼音让系统候选窗显示 `ni'hao`，但向应用返回的
`Preedit` 始终是空字符串；只有提交结果 `你哈` 到达。自绘层因此没有任何
非空预编辑可以画，不能靠调整光标或颜色修复。

这与 Slint 的“候选窗在、行内预编辑缺失”是同一个产品级阻塞点。要满足
内联组合，需要 TSF（Text Services Framework）或等价的原生文本服务桥，
而不是继续使用当前 winit 的 IMM32 路径。

## 11. 工程门禁

在隔离 manifest 上执行：

- `cargo fmt --check`：通过。
- `cargo clippy --all-targets -- -D warnings`：通过。
- `cargo build --release`：通过，无警告。
- `cargo test`：spike 尚无测试；不作为通过项。
- 根 workspace 未改动；M0 Slint 已归档指标未被覆盖。

测量辅助：

- `scripts/spike_winit_measure.ps1`
- `scripts/ui_check.py`
- 原始 JSON 与 IME 日志位于 `docs/spikes/winit-softbuffer/metrics/`

## 12. 未覆盖与风险

- 10 MB / 100 MB 文件打开、首屏和内存属于 M1，本 spike 未测。
- 安装包未制作；只能确认 release exe 为 `0.79 MiB`。
- 只在 Windows 11 150% 共享桌面测试，没有干净基准机或 Windows 10 复核。
- 100/125/150% 是应用内重渲染倍率，不是系统 DPI 切换。
- 标题栏按钮 hover、关闭 danger hover、拖拽、侧栏拖宽未截图验收。
- 无无障碍树、Snap Layouts、剪贴板和真实文档编辑。
- 单次 100 ms 滚动长帧与 IME 空 Preedit 都是后续运行时必须继续追踪的
  风险，不能因为平均帧率好而忽略。

## 13. 决策与下一步

**M0.1 NO-GO。不要开始 M1。**

推荐的下一个隔离 spike 是：

**原生 Win32 窗口 + Direct2D/DirectWrite + TSF。**

理由：

1. TSF 是该输入场景需要验证的正路；继续用 winit 的 IMM32 无法解决空
   `Preedit`。
2. Direct2D/DirectWrite 可同时验证 1 px 对齐、清晰文字、低内存和更短的
   窗口/呈现初始化路径。
3. 跨平台内核仍留在 `nib-core` / `nib-syntax`；Windows 外壳可以单独分层。
4. 复用 token、细线栅格规则、直接呈现策略、CUA 输入测试和测量脚本。

不建议直接回到 Slint + femtovg；它的启动、RSS、滚动和 IME 四项同时失败。
也不建议在未证明 TSF 前进入 M1。下一 spike 必须重新通过本报告中的同一组
硬门禁，尤其要拿到微软拼音的非空组合串并实测 200 ms / 60 MB。
