# Nib M0.3 报告：软件 DC、TSF/COM 延后、混合首帧实验与冷启动复测

日期：2026-12-01  
结论：**COM 初始化已移出首帧路径，应用内首帧降到约 148 ms（shell）/ 119–131 ms（IME）；但进程启动 + 首帧总耗时 p50 仍为 264–310 ms（较低负载轮 245–258 ms），最好单次 219.8–223.1 ms，冷启动门禁仍未通过。混合首帧实验已实测并拒绝：只省约 10 ms，稳态多约 8 MB，切换还有约 17 ms 冻结。整体仍为 NO-GO，不进入 M1。**

## 1. 结论摘要

内存口径已确认：**60 MB 按进程独占 Private 验收，Working Set 仅作参考。**

| 门禁 | 目标 | 最终实测 | 结论 |
|---|---:|---:|---|
| 空载 Private，shell | <= 60 MB | **51.1–51.6 MB** | 通过，余量约 8.4 MB |
| 空载 Private，IME | <= 60 MB | **49.2–49.3 MB** | 通过 |
| 冷启动到首帧，shell，ShellExecute | <= 200 ms | **p50 280 / p95 351 ms** | 失败 |
| 冷启动到首帧，shell，CreateProcess | <= 200 ms | **p50 310 / p95 423 ms** | 失败 |
| 冷启动到首帧，IME，ShellExecute | <= 200 ms | **p50 276 / p95 433 ms** | 失败 |
| 冷启动到首帧，IME，CreateProcess | <= 200 ms | **p50 264 / p95 356 ms** | 失败 |
| 冷启动最好单次（热缓存） | <= 200 ms | **223.1 ms；较低负载轮 219.8 ms** | 仍失败 |
| 按键到重绘，44 键 | <= 16 ms | **p50 6.93 / p95 9.11 ms** | 通过 |
| 1M 行滚动帧间隔 p50 | 60 Hz | **15.955 ms** | 基本贴住 60 Hz |
| 1M 行滚动帧间隔 p95 | 无明显掉帧 | **19.469 ms** | 失败，约 51 fps |
| 1M 行滚动帧间隔 p99 / max | — | **21.457 / 23.515 ms** | 仍有一次 vblank 抖动 |
| 1M 行虚拟空闲 | 不持续重绘 | **0 帧 / 128 行抓取** | 通过 |
| 微软拼音行内组合 | 组合串显示在行内 | **`ni'hao` 可见** | 通过 |
| Space 提交 | 输出候选中文 | **`你好`** | 通过 |
| 退格同步 TSF | `OnTextChange` | **成功** | 通过 |
| 失焦组合处理 | 提交有效中文 | **仍提交原始拼音 `nihao`** | 失败 |
| 100 / 125 / 150% 细线 | 1 个物理像素 | **36/36 通过** | 通过 |
| Release 二进制 | 安装包 <= 20 MB | **435,712 B / 0.416 MiB** | 安装包未制作 |
| Authenticode | 可验证发布签名 | **NotSigned** | 无证书，未伪造签名 |

本轮真正的新发现是 **`CoInitializeEx` 在主线程占 54–63 ms**，而 shell
首帧并不需要 COM。把 COM 初始化延迟到 `start_tsf()` 后，应用内首帧从
约 `161–188 ms` 降到代表性样本 `148.42 ms`（shell）和
`118.83–131.18 ms`（IME）。但 `pre_main` 仍有约 `87–91 ms`，窗口创建
约 `56–79 ms`，D2D DC target 初始化约 `43–59 ms`，总耗时仍超 200 ms。

内存仍按上一轮 1920×1080 可见窗口的 51.1–51.6 MB 验收；本轮复测会话
把窗口压回约 1280×720，Private 只有 18 MB 左右，**该数字不能与
1920×1080 门禁直接比较**。

## 2. M0.3 变更

1. **软件呈现改为窗口 DC。**
   - 新增 `ID2D1DCRenderTarget` 直接绑定 `GetDC(hwnd)` 的路径。
   - 不再创建 1920×1080 DIB，不再每帧 `BitBlt`。
   - `--render=software-dc` 成为默认；`--render=software` 保留
     `ID2D1HwndRenderTarget` 对照；`--render=hardware` 保留硬件对照。
   - `NIB_DC_DIB=1` 可切回“DC + DIB + BitBlt”路径做对照。
2. **首帧后再激活窗口。**
   - `ShowWindow(SW_SHOWNOACTIVATE)` → `UpdateWindow` 首帧 →
     `SetForegroundWindow` / `SetFocus`。
   - 规避 `ShowWindow(SW_SHOW)` 同步等待 500–800 ms 的问题。
3. **TSF 延后初始化。**
   - `App::new` 只创建 `TextState`，不再初始化 TSF。
   - 首帧、`SetForegroundWindow`、`SetFocus` 之后才调用
     `App::start_tsf()`。
   - `start_tsf()` 初始化 `Tsf`、调用 `focus()`、启动 33 ms IME 轮询
     定时器，然后重绘。
4. **COM 延后初始化。**
   - 主线程不再在 `main()` 开头调用 `CoInitializeEx`。
   - `start_tsf()` 在初始化 TSF 前才调用 `CoInitializeEx`；shell 路径
     完全不初始化 COM。
   - D2D/DWrite 在不初始化 COM 的情况下已验证可正常创建和首帧绘制。
   - `App` 记录 `com_initialized`，退出时只对实际初始化过的路径调用
     `CoUninitialize`。
5. **启动测量拆分。**
   - `main()` 用 `GetProcessTimes` 记录“进程创建 → 进入 `main()`”的
     `pre_main_ms`。
   - summary 同时写入 `pre_main_ms`、`startup_ms` 和阶段时间线。
   - 新增 `NIB_BOOT_TRACE` 文件追踪，以及
     `scripts/spike_d2d_startup.ps1` 的 40 次启动对照。
6. **活动行才测量文本。**
   - 原先每帧对每个可见行调用 `measure()` 创建 DWrite 布局；现在只测活动行。
   - preedit 也限制在活动行绘制，修掉潜在的多行重复 preedit。

## 3. 内存分解

10 秒可见窗口、启动后空闲采样，单位 MB Private：

| 组成 | Private | 说明 |
|---|---:|---|
| 空白 Win32 可见窗口 | 43.0–43.8 | DWM 合成后的进程地板 |
| D2D DC 窗口 target + DWrite | 45.4–46.5 | 只加约 2.5–3.5 MB |
| 完整 shell（DC 窗口） | 51.1–51.6 | UI、字体、状态栏等再加约 5 MB |
| 完整 IME（DC 窗口） | 49.2–49.3 | IME 探针的界面更简单 |
| D2D DC + DIB + DWrite（对照） | 53.4–53.6 | DIB 多占一张全窗位图 |
| D2D Hwnd 软件（对照） | 61.2–61.4 | 两张全窗位图，超 60 MB |
| D2D Hwnd 硬件（对照） | 88.9–89.4 | 不可行 |

按 1920×1080、32 bpp 计算，一张全窗位图是 7.91 MiB；Hwnd 软件模式在
首帧时分配第二张，因此比 DC 窗口路径多约 8 MB，正好是 M0.2 超标的量级。

**本轮复测注意：** 2026-12-01 的会话主屏为 1280×800，Windows 把
1920×1080 窗口压回约 1280×720，空载 Private 只有
`18.2–18.8 MB`。这组数字与 1920×1080 的 51 MB 不是同一场景，不能拿来
宣称内存进一步下降；60 MB 门禁仍按上一轮 1920×1080 的 51.1–51.6 MB
验收。COM/TSF 延后只改变初始化时机，稳态仍会创建同一套对象。

## 4. 冷启动

### 4.1 测量口径

- `pre_main_ms`：`GetProcessTimes` 的进程创建时间到 `main()` 读取时刻。
- `startup_ms`：`main()` 到第一帧 `EndDraw` 完成。
- `internal_total_ms`：`pre_main_ms + startup_ms`。
- `cold_start_ms`：`first_frame_unix_ms - Process.StartTime`，用于校验内部
  拆分。
- 下表是**重复启动、文件缓存已热**的结果，不是重启后的首次磁盘冷加载。
- 当前 release **未签名**（`NotSigned`），不能代表签名安装包的
  Defender/SmartScreen 行为。

### 4.2 40 次启动结果

清理后的最终源码在 2026-12-01 00:55 复跑，每种组合 40 次。该轮宿主
负载明显偏高（首样本 `pre_main` 为 `557 ms`，p95 被抬高），因此同时
保留上一轮同逻辑、较低负载的 40 次结果作对照。

最终源码复跑（`metrics/startup-final.json`），单位 ms：

| 启动方式 | 探针 | pre_main p50 / p95 | 应用内首帧 p50 / p95 | 总耗时 p50 / p95 | 最小值 |
|---|---|---|---:|---:|---:|
| ShellExecute | shell | 95.5 / 140.9 | 179.6 / 216.8 | **280.1 / 351.0** | 223.4 |
| ShellExecute | IME | 94.1 / 168.2 | 182.6 / 273.5 | **276.3 / 433.0** | 226.2 |
| CreateProcess | shell | 115.3 / 164.9 | 193.2 / 253.8 | **310.0 / 422.7** | 223.1 |
| CreateProcess | IME | 94.1 / 143.8 | 167.5 / 223.8 | **264.0 / 356.5** | 229.6 |

上一轮同逻辑清跑（`metrics/startup-com-deferred-final.json`），单位 ms：

| 启动方式 | 探针 | pre_main p50 / p95 | 应用内首帧 p50 / p95 | 总耗时 p50 / p95 | 最小值 |
|---|---|---|---:|---:|---:|
| ShellExecute | shell | 90.5 / 122.7 | 164.0 / 173.5 | **252.5 / 298.6** | 234.7 |
| ShellExecute | IME | 90.8 / 107.8 | 157.2 / 255.2 | **248.4 / 354.3** | 233.4 |
| CreateProcess | shell | 87.4 / 135.9 | 154.2 / 268.0 | **244.8 / 378.2** | 219.8 |
| CreateProcess | IME | 89.9 / 127.6 | 166.0 / 217.1 | **257.5 / 345.1** | 239.5 |

关键结论：

- **COM 延后是有效优化。** 阶段样本中主线程不再有 54–63 ms 的
  `CoInitializeEx`，shell 应用内首帧降到 `148.42 ms`。
- **IME 不再是异常项。** TSF 和 COM 都在首帧之后初始化；本次 IME 阶段
  样本首帧 `118.83–131.18 ms`，`tsf_ready` 在 `184.96–192.26 ms`。
- **最好单次仍超目标。** 上一轮 shell 最好 `219.8 ms`、IME `233.4 ms`；
  最终源码复跑最好 `223.1 ms`（shell）和 `226.2 ms`（IME）。即使只取
  最优单次，也没有 200 ms 余量。
- **pre_main 仍是硬成本。** 较低负载轮 p50 约 `87–91 ms`，最终源码复跑
  p50 升到 `94–115 ms`；首轮或 AV 扫描时会出现 `554–557 ms` 级异常样本。
- **p95 抖动明显。** 应用内首帧 p95 到 `273.5 ms`，总耗时 p95 最高
  `433.0 ms`；模式切换和系统负载会放大尾延迟。
- **最终源码复跑更慢不代表代码回归。** 两轮二进制同为 `435,712 B`，
  渲染路径未变；最终复跑 p50 高出 `20–55 ms`，与首样本冷缓存和宿主
  负载升高一致。冷启动结论按两轮合并判断，仍为失败。
- **两种启动方式没有稳定胜负。** p50 差值在噪声范围内，不能据此断定
  某一种启动方式能解决问题。

### 4.3 阶段样本

一次 shell（距 `main()` 起算）：

| 阶段 | ms |
|---|---:|
| 窗口创建完成 | 61.060 |
| Direct2D / DirectWrite 初始化完成 | 61.340 |
| DC render target 完成 | 110.830 |
| `before_show` | 110.870 |
| `after_show`（`SW_SHOWNOACTIVATE`） | 121.560 |
| `first_frame` | **148.420** |
| `after_foreground` | 227.130 |

一次 IME（距 `main()` 起算）：

| 阶段 | ms |
|---|---:|
| 窗口创建完成 | 52.040 |
| DC render target 完成 | 89.910 |
| `first_frame` | **118.830** |
| `after_foreground` | 175.860 |
| `tsf_ready` | **186.210** |

`first_frame` 到 `after_foreground` 约 `45–79 ms`，说明
`SetForegroundWindow` 已不在首帧路径上；`tsf_ready` 晚于 IME 首帧约
`55–67 ms`，TSF/COM 确实在首帧之后初始化。

`hwnd_render_target` 阶段仍占约 `43–59 ms`，是应用内的最大单项。它包含
`ID2D1DCRenderTarget` 的软件光栅器初始化，不是简单的 `GetDC`。

最终源码复跑的阶段样本受同一轮负载影响更大：shell 首帧 `161.60 ms`，
IME 首帧 `158.09 ms`；DC target 分别约 `63.4 ms` 和 `69.1 ms`。因此
上表保留较低负载轮的代表性样本做预算拆分，不把负载差异误记为代码变化。

### 4.4 失败实验

1. **工作线程预创建 D2D DC target。**
   - 让 worker 预创建 target，主线程同时建窗口。
   - worker 的 `CreateDCRenderTarget` 约 `146 ms`，比主线程的
     `43–59 ms` 更慢；总耗时没有改善。
   - 结论：不采用，代码已移除。
2. **D2D DC target 使用 hardware/default 类型。**
   - target 创建更慢，约 `108–128 ms`。
   - 1280×720 下 Private 已到 `45–47 MB`，明显高于 software 的
     `16–17 MB`；1920×1080 下没有安全余量。
   - 结论：不采用，保持 software DC。
3. **Hwnd 软件 target 首帧 → 首帧后切 DC 稳态（混合首帧）。**
   - 已实现并实测：应用内首帧 `138.39 ms`，只比干净 DC 样本
     `148.42 ms` 快约 `10 ms`。
   - 首帧 Hwnd target 创建 `65.66 ms`，并不比 DC target 的
     `43–59 ms` 快。
   - 切换后重绘一次耗时 `16.88 ms`，`render` p50 / p95 为
     `16.878 / 20.544 ms`，用户会看到一次可见停顿。
   - 1280×720 下 Private：首帧 `33.25 MB`、idle `34.02 MB`，
     10 秒后仍为 `26.2–26.3 MB`；DC-only 约 `18.6 MB`，稳态多约 `8 MB`。
   - 结论：收益约 `10 ms`、稳态多约 `8 MB`，还有切换冻结，不采用；
     代码已移除。
4. **1×1 Hwnd target 预热。**
   - 预热本身耗时 `93.73 ms`，说明成本是 D2D 软件光栅器初始化，
     不是窗口尺寸或全窗位图。
   - 结论：预热仍压不进 200 ms 预算，不采用；代码已移除。

### 4.5 环境噪声

- 本轮机器上 `ekrn`（ESET）持续活跃，首轮启动的 `pre_main` 出现过
  `554 ms`。这是 AV/加载器路径的真实尾延迟，不是应用内绘制。
- 2026-12-01 00:55 的最终源码复跑首样本 `pre_main` 为 `557 ms`，
  40 次 p50 整体上移；该轮用于确认最终源码仍失败，不用于替代较低
  负载轮的预算拆分。
- 当前会话主屏为 1280×800，窗口被压回约 1280×720；真实 1920×1080
  门禁仍以旧会话数据为准。
- 当前 release 未签名；签名安装包对 SmartScreen/加载器的影响尚未验证。

## 5. 滚动、按键与空闲

本节数据在 COM/TSF 延后前测得，渲染路径未变，仍作为当前 M0.3 的
滚动/按键基线。

10 秒 1M 行自动滚动，窗口 DC：

| 指标 | 实测 |
|---|---:|
| 有效帧间隔 | 561 |
| p50 | 15.955 ms |
| p95 | 19.469 ms |
| p99 | 21.457 ms |
| max | 23.515 ms |
| 单帧 render p50 | 10.834 ms |
| 单帧 render p95 | 15.401 ms |
| EndDraw p50 / p95 | 2.985 / 4.465 ms |
| BitBlt | 0（窗口 DC 直接呈现） |
| 行抓取 | 37,376 次 |

37,376 = 584 次渲染 × 64 行口径（含预热）；绘制循环本身只遍历可见行。
滚动按 15.5 ms 目标节流，p50 已贴住 60 Hz；剩余 p95/p99 抖动来自软件
光栅化（render p95 15.4 ms），不是 BitBlt 或 DWM 等待。

对比：

- M0.2 Hwnd 软件：p50 16.713、p95 23.705、p99 46.343 ms。
- M0.2 硬件：p50 16.627、p95 20.961、p99 30.797 ms。
- 本轮窗口 DC：p50 15.955、p95 19.469、p99 21.457 ms。

窗口 DC 的尾延迟优于前两条路径，但 p95 仍比 16.67 ms 多约 2.8 ms。

44 个 Unicode 内容键：

- 发送成功 `44/44`，收到 `44` 个输入样本。
- p50 `6.926 ms`、p95 `9.114 ms`、max `14.576 ms`。
- 通过 16 ms 门禁；该口径不含 IME 转换时间。

虚拟空闲 probe：

- 2 秒内 0 个持续帧。
- 行抓取 128 次，来自首帧的两次绘制，不是持续重绘。

## 6. 中文 IME

窗口 DC + TSF/COM 延后模式下重新验证微软拼音：

- 行内组合 `ni'hao` 可见，组合下划线正确。
- Space 提交后 TSF 调用
  `SetText range=30..36 inserted="你好"`，随后 `SetSelection 32..32`。
- Backspace 删除后出现
  `OnTextChange_notify range=31..32 new_end=31`。
- IME 阶段样本首帧 `118.83–131.18 ms`，`tsf_ready` 在
  `184.96–192.26 ms`，没有再阻塞首帧。
- 最终源码复跑的 IME 样本首帧 `158.09 ms`、`tsf_ready 264.52 ms`，
  同样保持 TSF/COM 在首帧之后。

证据：

- `ime-inline-dc.png`
- `ime-committed-dc.png`
- `metrics/ime-window-dc-final.log`
- `nib-window-dc.png`（上一轮 1920×1080 真实窗口截图）

仍未解决：

- **失焦提交原始拼音。** `NIB_IME_BLUR_MODE=none` 下仍复现，且
  `SetText inserted="nihao"` 发生在 `WM_NCACTIVATE` 之前；这是 TSF/输入法
  主动提交，应用层 `Tsf::blur()` 无法修复。
- `ITfContextOwnerCompositionSink::AdviseSink` 返回 `0x80040202`，组合范围
  仍靠 `EnumCompositions` 33 ms 轮询。
- 搜狗拼音不满足行内组合；当前验收只对微软拼音成立。
- `GetTextExt` 仍是等宽单行估算，未处理多行、横向滚动和比例字体。

## 7. 视觉与呈现

- 六张 100/125/150% 亮暗截图经 `ui_check.py` 检查：**36/36 通过**。
- 真实窗口截图 `nib-window-dc.png` 为 1920×1080，标题栏、侧栏、查找浮层、
  状态栏和窗口按钮均正常，没有黑屏或残影。
- 窗口 DC 路径没有应用侧后备缓冲；依赖 DWM 的窗口重定向表面。
  拖拽缩放、最小化/还原、遮挡恢复下的闪烁与内容保留尚未做自动化验收，
  已记入 known-gaps。

## 8. 工程门禁

- `cargo fmt --check`：通过。
- `cargo test --release`：通过，0 个测试。
- `cargo clippy --all-targets -- -D warnings`：通过，0 warning。
- release 二进制：`435,712 B` / `0.416 MiB`。
- SHA-256：`6037F4B7546CBD4582BE60C4892ABADA91513CFCD40D05D938089D20B908BD55`。
- Authenticode：`NotSigned`；当前没有证书，未制作或伪造签名安装包。

原始数据：

- `metrics/startup-com-deferred-final.json`
- `metrics/startup-final.json`
- `metrics/startup-phases-final-shell.json`
- `metrics/startup-phases-final-ime.json`
- `metrics/startup-phases-com-shell.json`
- `metrics/startup-phases-com-ime.json`
- `metrics/ime-window-dc-com-deferred.log`
- `metrics/ime-window-dc-final.log`
- `metrics/measure-window-dc-final.json`
- `metrics/baseline-visible-10s.json`
- `metrics/baseline-dc-modes.json`
- `metrics/hybrid-first-frame-smoke.json`
- `metrics/hybrid-first-frame-phases.json`
- `metrics/hwnd-prewarm-smoke.json`
- `metrics/hwnd-prewarm-phases.json`

## 9. 判断与下一步

**COM/TSF 延后已经消除了首帧路径上的 54–63 ms 阻塞，但冷启动仍为 NO-GO。**

剩余硬门禁：

1. **冷启动 200 ms。** 两轮 40 次热缓存 p50 `245–310 ms`，最好单次
   `219.8 ms`（历史清跑）/ `223.1 ms`（最终源码复跑）。当前首帧预算
   大致是：
   - `pre_main`：`87–91 ms`；
   - 窗口创建：`56–79 ms`；
   - D2D DC target：`43–59 ms`；
   - 首帧绘制：约 `25–40 ms`。
   继续在现有“纯 DC 首帧”架构上压缩，空间已经很小。下一步需要产品级
   取舍：
   - **混合首帧已测并拒绝。** 它只省约 `10 ms`，首帧 target 创建仍需
     `65.66 ms`，稳态 Private 多约 `8 MB`，切换冻结 `16.88 ms`。
   - **1×1 预热已测并拒绝。** 预热本身 `93.73 ms`，证明瓶颈是软件光栅器
     初始化，不是窗口尺寸。
   - 或评估 `WS_EX_NOREDIRECTIONBITMAP` + DirectComposition。
   - 或确认 200 ms 是否允许排除 AV/加载器与首次 DWM 合成。
2. **滚动 60 Hz 尾延迟。** p50 已达标，p95 19.5 ms 来自软件光栅化。
   下一步应优化文本绘制（字形缓存、减少格式/布局、局部重绘），而不是
   继续调 BitBlt 或 DWM。

IME 失焦提交需要 TSF 文本服务级修复，应用层 focus 调用已证明无效。

当前没有代码签名证书，不能验证签名 release 的加载器/SmartScreen 行为；
也没有把 AV 排除项写进系统。未进入 M1。
