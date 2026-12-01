# Nib M4 报告：打磨与发布

日期：2026-12-01  
运行时：**Win32 + Direct2D 软件 DC + DirectWrite + TSF**  
结论：TSF 局部窗口、渲染缓存/脏区、100 MB mmap、冷启动重构、侧栏拖拽、
测量脚本修正和 IME 失焦提交已落地。100k 连续输入、100k 滚动、内存、
100 MB 打开、DPI、侧栏、IME 和安装闭环通过；冷启动 p50、100 MB
进程到首帧（1/3 次）和 100 MB 帧间隔 p95 仍未达标，benchmark 门禁
也仍有超 10% 项，因此不宣称“全部硬指标验收通过”。

## 1. 关键改动

- **TSF 局部窗口**：`TextState` 只暴露光标附近窗口，维护文档 UTF-16
  坐标与 TSF ACP 坐标的双向映射；光标离开安全区或跨窗口编辑时重新
  对齐并通知 `OnTextChange`。移除了 8 MB 关闭 TSF 的限制，≤50 MB
  可编辑文档保持 IME 可用。
- **渲染热路径**：按主题缓存 `ID2D1SolidColorBrush`，按行文本/字号/
  语法版本缓存 `IDWriteTextLayout`（固定容量），单行未引起滚动、换行
  或浮层变化时用 `PushAxisAlignedClip` 只重绘脏行和状态栏；跨行/滚动/
  主题变化退回全量重绘。
- **100 MB 只读后端**：`CreateFileMappingW` + `MapViewOfFile` RAII
  映射，稀疏行索引前 2,000 行同步建立、其余后台补齐；UTF-8/UTF-8 BOM
  走映射路径，UTF-16 大文件保留安全回退。
- **冷启动**：`Settings::load()` 只加载一次；D2D/DWrite/字体预取和
  设置读取在后台并行；`shell32`/`ole32`/`comdlg32` 配置 `/DELAYLOAD`；
  Slint token 由 `build.rs` 在编译期生成静态表。
- **tree-sitter 体积**：所有 tree-sitter 包使用 `opt-level = "z"`；
  实测只减少 20,480 B（0.18%），不作为主要启动收益。
- **侧栏拖拽**：范围 160–420 px，右边界 4 px 命中 `IDC_SIZEWE`，
  松手持久化到 `settings.toml`，便携模式写入 `NibData/settings.toml`。
- **IME 失焦提交**：`WM_ACTIVATE(WA_INACTIVE)` / `WM_KILLFOCUS` 前，
  若存在活动组合，经 `ITfKeystrokeMgr` 让 IME 处理空格完成提交；
  无组合时不执行，避免插入空格。
- **测量修正**：`measure_m3.ps1` 移除逐字符 2 ms 注入延迟；
  `smoke_m1_100mb.ps1` 拆分按键延迟与持续滚动帧间隔，并修正 DPI
  虚拟化与焦点；`bench_gate.ps1` 支持单 P-Core、轮间冷却和 median。

## 2. 全量验证

| 检查 | 结果 | 证据 |
|---|---|---|
| `cargo fmt --all -- --check` | 通过 | 终端输出 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过 | 终端输出 |
| `cargo test --workspace` | 46 个测试通过 | `docs/metrics/m4-cargo-test-current.log` |
| M1 100 MB 打开/翻页/滚动 | 通过（性能有缺口） | `docs/metrics/m4-100mb-current-*` |
| M2 编辑/查找/替换/多光标 | 通过 | `scripts/smoke_m2.ps1` |
| M3 十语言/双主题 | 20/20 `tsf=ready` | `docs/metrics/m4-m3-smoke-after-size.txt` |
| M4 命令面板/设置/快捷键/便携 | 通过 | `docs/metrics/m4-package-current.log` |
| 中文 TSF IME | 内联/候选/提交/退格/失焦通过 | `docs/metrics/m4-ime-*-current.log` |
| 三档 DPI 1 px 边界 | 36/36 通过 | `docs/ui/ui-check-current.json` |
| 侧栏拖拽/夹取/持久化 | 通过 | `docs/metrics/m4-sidebar-current.log` |
| 便携包内部冒烟 | 通过 | `docs/metrics/m4-package-current.log` |
| 安装/卸载冒烟 | 退出码 0/0 | `docs/metrics/m4-install-current.log` |
| benchmark 10% 门禁 | 失败 | `docs/metrics/m4-bench-{b,c}.log` |

## 3. 指标总表

环境：Windows 11 26200，i5-1340P，16 逻辑处理器，1280×720 逻辑窗口，
系统缩放 150%，共享桌面。

| 指标 | 目标 | 最终实测 | 结论 |
|---|---:|---:|---|
| 冷启动 p50 | ≤200 ms | 314.061 ms | 失败 |
| 冷启动 p95 | ≤200 ms | 389.897 ms | 失败 |
| 冷启动最快 | ≤200 ms | 242.289 ms | 失败 |
| `pre_main` p50 | 观察项 | 111.239 ms | — |
| `window_created` p50 | 观察项 | 67.915 ms | — |
| `render_target` p50 | 观察项 | 156.447 ms | — |
| 应用内首帧 p50 | 观察项 | 197.209 ms | — |
| 空载 Private | ≤60 MB | 18.00–18.14 MB | 通过 |
| 10 MB Private | ≤80 MB | 35.67–37.23 MB | 通过 |
| 100 MB Private | ≤80 MB | 20.70–20.81 MB | 通过 |
| 100 MB `Document::open` | ≤30 ms | 6.867–10.167 ms | 通过 |
| 100 MB 进程到首帧 | ≤300 ms | 217.404 / 344.664 / 256.737 ms | 1/3 通过 |
| 100 MB 打开到首帧 | ≤300 ms | 25–38 ms | 通过 |
| 100 MB render p95 | 观察项 | 9.658–10.285 ms | — |
| 100 MB 帧间隔 p95 | ≤16.7 ms | 18.642–30.350 ms | 失败 |
| 100k 连续输入 render p95 | ≤8 ms | 5.341–7.830 ms | 通过 |
| 100k 连续输入 key p95 | ≤16 ms | 8.713–13.167 ms | 通过 |
| 100k 文件尾输入 render p95 | ≤8 ms | 6.394 ms | 通过 |
| 100k 文件尾输入 key p95 | ≤16 ms | 10.810 ms | 通过 |
| 100k 滚动 render p95 | ≤16 ms | 9.178–9.464 ms | 通过 |
| 100k 滚动 key p95 | ≤16 ms | 8.959–10.222 ms | 通过 |
| 安装包 | ≤20 MB | 3.33 MB | 通过 |
| 可执行文件 | 观察项 | 11,411,968 B | — |

冷启动 20 次原始值：`docs/metrics/m4-startup-current.json`。
空载/10 MB：`docs/metrics/m4-memory-current.json`。
100k 输入：`docs/metrics/m4-typing-current-run{1,2,3}.json`、
`m4-typing-current-at-end.json`。
100k 滚动：`docs/metrics/m4-scroll-current-run{1,2,3}.json`。
100 MB：`docs/metrics/m4-100mb-current-summary-run{1,2,3}.json`、
`m4-100mb-current-phases-run{1,2,3}.json`。

## 4. 优化收益与测量修正

| 项目 | 优化前 | 最终 | 说明 |
|---|---:|---:|---|
| 100 MB 空闲 Private | 146.18 MB | 20.70–20.81 MB | mmap + 稀疏索引，代码收益 |
| 100 MB `Document::open` | 427.47 ms | 6.867–10.167 ms | mmap + 稀疏索引，代码收益 |
| 100 MB 进程到首帧 | 634.92 ms | 217–345 ms | 代码收益，仍非稳定达标 |
| 100k 连续输入 key p95 | 52.502 ms | 8.713–13.167 ms | 混合收益，见下 |
| 100k 连续输入 render p95 | 16.823 ms | 5.341–7.830 ms | 渲染缓存/脏区为主 |
| 冷启动 p50 | 314.177 ms | 314.061 ms | 并行预取被加载波动抵消，仍失败 |
| exe 体积 | 11,431,936 B | 11,411,968 B | tree-sitter `opt-level=z` + IME 修复 |

100k 连续输入的 52.502 ms 与最终值不是同一测量口径。M3 旧脚本在
`WM_KEYDOWN` 与 `WM_CHAR` 之间插入 2 ms `Start-Sleep`，在默认 15.6 ms
时钟粒度下会放大为 15–31 ms；移除后本身就会显著降低 key p95。因此
不能把 52.502 → 8.713 全部归因于代码优化。可单独归因的代码收益是
render p95 16.823 → 5.341–7.830 ms，以及相同脚本下的 TSF 局部窗口
避免了整篇 `splice`。原始旧数据保留在 `docs/metrics/m3-*`，
不覆盖、不删除。

tree-sitter `opt-level="z"` 的独立复测：11,431,936 B → 11,411,456 B，
减少 20,480 B（0.18%）；最终 exe 因 IME 修复增加到 11,411,968 B。
这不是有效的体积优化，报告中只作为“已评估、收益很小”记录。

## 5. 中文 IME

当前 release 使用微软拼音实测：

- 输入 `nihao`：内联组合 `ni'hao`，候选框显示“你好”；
- 空格提交：`SetText doc=0..0 inserted="你好"`；
- 退格：文档回到 `你`；
- 最小化失焦：再次提交 `SetText inserted="你好"`，`blur_set_text_count=1`。

证据：

- `docs/ui/m4-ime-inline-current/ime-inline-screen.png`
- `docs/ui/m4-ime-inline-current/ime-committed-screen.png`
- `docs/ui/m4-ime-inline-current/ime-backspace-screen.png`
- `docs/ui/m4-ime-blur-current/ime-blur-inline-screen.png`
- `docs/ui/m4-ime-blur-current/ime-blur-committed-screen.png`
- `docs/metrics/m4-ime-inline-current.log`
- `docs/metrics/m4-ime-blur-current.log`

`ime_profile_active langid=0x0000` / `0x80070057` 仍出现在测试钩子日志中，
但组合、候选和提交均实际成功；该钩子只在 `NIB_IME_PROFILE=ms-pinyin`
时运行，不属于发布路径。

## 6. 打包与安装

| 文件 | 大小 | SHA-256 |
|---|---:|---|
| `target/release/nib-app.exe` | 11,411,968 B | `F7A45437BF2D64AE49C58B951AB083CA37331F1AFE714960C9598709E77A2603` |
| `dist/Nib-0.1.0-portable.zip` | 1,944,256 B | `9FEE2C68928B41F0AC444D97627F4B59D3EDA8EFEC947397FBB0806C2CED631E` |
| `dist/Nib-Setup-0.1.0.exe` | 3,330,476 B | `BDBB09D461DAE67209C1AA6E75CF199111A711B061B2B6044716255CAFF05089` |

静默安装退出码 0，静默卸载退出码 0，安装后首帧 244.081 ms，
安装目录已删除。`nib-app.exe` 和安装包均为 `NotSigned`；便携 zip
不是 PE 文件，`UnknownError` 不应解释为已签名。

`/DELAYLOAD` 证据：`dumpbin /dependents` 显示延迟加载
`shell32.dll`、`ole32.dll`、`comdlg32.dll`；`/imports` 确认
`DragQueryFileW`/`DragAcceptFiles`/`DragFinish`、
`CoInitializeEx`/`CoUninitialize`/`OleInitialize`/`CoCreateInstance`、
`GetSaveFileNameW`/`GetOpenFileNameW` 均在延迟加载段。
原始输出：`docs/metrics/m4-delayload-dumpbin.txt`。

## 7. 基准门禁

`-Affinity 1 -Aggregate median -CooldownSeconds 30` 的第二次复测
有 5 项超过 10%：`find regex` +17.38%、`line_text` +16.43%、
`position_to_char` +18.58%、`replace regex capture` +11.20%、
viewport 滚动 +12.89%。冷却 60 秒的第三次复测剩 `line_text` +34.67%、
`position_to_char` +26.05% 两项失败；同轮 `find literal` -13.63%、
`replace regex capture` -5.34%。

同一构建的跨轮方向不一致，说明共享桌面争用/降频仍占主导；但门禁规则
是“同一协议超过 10% 即失败”，所以本轮不关闭、不调阈值。原始值：
`docs/metrics/m4-bench-baseline-affinity1.json`、
`m4-bench-samples-affinity1-{a,b,c}.json`、
`m4-bench-{a,b,c}.log`。

## 8. 发布判断

已完成并可交付审核：TSF 局部窗口与 IME、渲染缓存/脏区、100 MB mmap、
冷启动并行化/延迟加载、侧栏拖拽、测量修正、打包安装和 36/36 DPI。

仍未达标：

- 冷启动 p50 314.061 ms，超过 200 ms；
- 100 MB 进程到首帧 3 次中 2 次超过 300 ms；
- 100 MB 帧间隔 p95 18.642–30.350 ms，超过 16.7 ms；
- benchmark 门禁仍有 2–5 项超过 10%；
- 安装包未签名，且没有 Windows 10 实机与全新机器安装验证；
- tree-sitter 体积优化只减少 20,480 B，不能作为启动优化成果。

完整缺口见 `docs/known-gaps.md`。
