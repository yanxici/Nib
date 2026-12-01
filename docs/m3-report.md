# Nib M3 报告：语法与主题

日期：2026-12-01  
运行时：**Win32 + Direct2D/DirectWrite + TSF**  
结论：语法高亮、亮暗主题、字号和行宽限制已完成；十种语言的双主题截图、
解析耗时和 100k 行性能均有 release 证据。M4 的 TSF 局部窗口与渲染热路径
优化后，100k 行连续输入已回到 render p95 ≤8 ms、key p95 ≤16 ms。

## 1. 交付范围

- 内置十种语言：Rust、JavaScript、TypeScript、TSX、Python、JSON、TOML、
  Markdown、C、C++；超过原计划的八种。
- 扩展名检测覆盖 `rs`、`js/mjs/cjs/jsx`、`ts/mts/cts`、`tsx`、
  `py/pyi`、`json/jsonc`、`toml`、`md/markdown/mdx`、`c/h`、
  `cc/cpp/cxx/hpp/hh/hxx`。
- tree-sitter 在独立 `nib-syntax` 工作线程解析；UI 线程只接收可视行的
  `StyleSpan`，不把语法树或全文塞进渲染模型。
- 编辑后以旧树和最小文本差异 reparse；未变化的文本片段复用树与行索引。
- 大文件只解析一个稳定窗口：8,192 行主体、上下各 2,048 行缓冲，
  以 1,024 行为桶对齐。滚动时按桶复用，避免每帧全文复制和全文解析。
- 浅色/暗色语法色全部来自 `ui/tokens.slint`；字号限制在
  10/11/12/13/15 px，行宽参考线限制在 60/80/100/120/160 列。
- 未知扩展名显示 `Plain Text`，超过 16 MB 的文档不启动语法解析。

## 2. 语言矩阵

脚本：`scripts/smoke_m3.ps1 -Theme both`  
环境：Windows 11 26200，1280×720 逻辑窗口，150% 缩放，DPI 144。

| 项目 | 结果 |
|---|---:|
| 语言 | 10 |
| 主题截图 | 20 |
| 状态栏语言识别 | 20/20 正确 |
| TSF 状态 | 20/20 `ready` |
| 首次解析耗时范围 | 0.065–1.355 ms |
| 首次解析平均耗时 | 0.371 ms |

十种语言的浅色、暗色截图均为 `docs/ui/m3-lang-*-light.png` 与
`docs/ui/m3-lang-*-dark.png`。原始记录：`docs/metrics/m3-languages.json`。

## 3. 100k 行性能

文件：`target/m3-perf/source-100k.rs`，2.85 MB，110,000 行；
使用软件 DC Direct2D，与本机最终默认运行时一致。

### 滚动

| 指标 | 结果 |
|---|---:|
| 首帧 | 207.512 ms |
| 渲染帧数 | 73 |
| render p50 / p95 | 10.511 / 15.908 ms |
| key p50 / p95 | 11.235 / 14.017 ms |
| 空闲 Private | 67.88 MB |
| 语法请求 | 37 |
| 全文复制 | 1 |
| 树复用 | 开启 |

滚动场景的 render p95 15.908 ms 和 key p95 14.017 ms 均低于 16 ms。
`docs/ui/m3-scroll-deep-light.png` 在第 1045 行仍保持完整语法着色。

### 连续输入

| 指标 | 结果 |
|---|---:|
| 输入样本 | 23 |
| render p50 / p95 | 11.897 / 16.823 ms |
| key p50 / p95 / max | 39.130 / 52.502 / 57.100 ms |
| 空闲 Private | 70.70 MB |
| 语法请求 | 2 |
| 全文复制 | 2 |

连续输入的 key p95 明显超过 16 ms，不能宣称“10 万行源码编辑不掉帧”。
该数据包含受控测试脚本的按键注入间隔，但验收使用同一条端到端口径，
因此仍按失败记录。

证据：`docs/metrics/m3-perf-scroll-final.json`、
`docs/metrics/m3-perf-typing-final.json`、
`docs/metrics/m3-perf-typing-real-keys.json`。

### M4 回填：TSF 局部窗口后的复测

以下数据来自 M4 最终 release（`target/release/nib-app.exe`，
11,411,968 B），使用同一 `scripts/measure_m3.ps1 -SkipScroll` 口径，
连续复跑 3 次：

| 指标 | 第 1 次 | 第 2 次 | 第 3 次 |
|---|---:|---:|---:|
| 输入样本 | 22 | 22 | 22 |
| input render p95 | 5.341 ms | 7.830 ms | 6.450 ms |
| key p50 | 7.929 ms | 8.464 ms | 10.234 ms |
| key p95 | 8.713 ms | 12.860 ms | 13.167 ms |
| 空闲 Private | 63.43 MB | 63.54 MB | 63.31 MB |

文件尾输入（`-AtEnd`）复测：input render p50/p95 = 5.207/6.394 ms，
key p50/p95 = 8.835/10.810 ms，23 个样本，Private 60.45 MB。

证据：`docs/metrics/m4-typing-current-run1.json` 至 `run3.json`、
`docs/metrics/m4-typing-current-at-end.json`。

## 4. 视觉

- 浅色语法色保持墨色正文、灰绿注释和克制的祖母绿关键字；暗色不是简单反色。
- 亮暗主题共用同一组语义 token，行号、当前行、选区、状态栏没有独立调色板。
- `m3-syntax-light.png`、`m3-typing-light.png` 和 `m3-scroll-deep-light.png`
  归档真实窗口帧。
- M4 的三档 DPI 复验也使用同一渲染路径，36/36 条 1 px 边界通过。

## 5. 自动化检查

- `cargo fmt --all -- --check`：通过。
- `cargo clippy --workspace --all-targets -- -D warnings`：通过。
- `cargo test --workspace`：46 个测试通过，其中 `nib-syntax` 4 个测试
  覆盖十种 grammar、扩展名检测和工作线程生命周期。
- 100k 行滚动、输入、语言矩阵和截图均为 release 二进制。

## 6. 结论与缺口

M3 的语法、主题和视觉能力完成；M4 回填后连续输入与滚动均在门禁内。
大文件只保留稳定语法窗口，超过 16 MB 不做语法高亮。完整缺口见
`docs/known-gaps.md`。
