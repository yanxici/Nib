# Nib M1 报告：可用编辑器

日期：2026-12-01  
运行时：**Win32 + Direct2D/DirectWrite + TSF**  
结论：功能闭环和视觉验收通过；100 MB 只读/10 MB 编辑/30 分钟 soak
均有 release 实测。仍保留大文件内存、IME 上限和若干 M2 功能缺口。

> 后续变更：M3/M4 将 TSF 全文 store 的上限从 16 MB 降至 8 MB，
> 因此本报告中“10 MB 文档 TSF ready”已经被最终配置取代。
> 当前门禁、10 MB 实测和 IME 状态以 `docs/m4-report.md` 与
> `docs/known-gaps.md` 为准。

## 1. 交付范围

- 打开、保存、另存为；UTF-8、UTF-8 BOM、UTF-16 LE/BE；LF/CRLF 保留。
- 光标、选区、复制、剪切、粘贴、撤销、重做。
- 行号、当前行高亮、状态栏（行/列、选区、编码、换行、大小、只读/IME）。
- 字面量查找、下一个匹配、跳到行。
- 未保存提示、关闭保护、新建文档。
- 鼠标滚轮、PageUp/PageDown；长行按视口裁剪，不换行。
- 超过 50 MB 自动只读；超过 16 MB 关闭 TSF；100 MB 首帧不等 TSF。
- TSF `GetText` 按 ACP 契约返回实际复制长度、run 长度和 `acpNext`；
  修复了 1 MB/10 MB 文件打开时 TSF 反复请求导致的长时间无响应。

## 2. 100 MB 文件

文件：`target/m1-100mb/nib-100mb.txt`，104,857,600 B，819,201 行；
固定长度 127 字符/行；以只读模式打开。

| 指标 | 结果 |
|---|---:|
| 进程启动到首帧 | 581.0 ms |
| `Document::open` | 290.3 ms |
| 打开完成到首帧 | 33.2 ms |
| 单帧渲染 p50 / p95 | 7.08 / 8.74 ms |
| 首帧 Private | 146.05 MB |
| 空闲 Private | 146.05 MB |
| 外部采样 Private 峰值 | 237.36 MB |
| TSF | off（只读大文件） |

结论：

- “打开 100 MB ≤1.5 s”通过（文档打开 290 ms）。
- “打开后首屏 ≤300 ms”通过（33 ms）。
- 若严格按“进程启动到首屏”口径，581 ms 超过 300 ms；本报告同时保留
  两个口径，不混用。
- Private 146 MB 远高于空载 60 MB 目标，因此只把 100 MB 视为“可打开、
  可滚动、只读”，不宣称满足轻量内存预算。

证据：`docs/ui/m1-100mb-light.png`、`target/m1-100mb/phases.json`、
`target/m1-100mb/summary.json`。

## 3. 10 MB 可编辑文件

文件：`target/m1-10mb/nib-10mb.txt`，10,485,760 B，81,921 行；
可编辑，TSF ready。

| 指标 | 结果 |
|---|---:|
| 进程启动到首帧 | 846.1 ms |
| `Document::open` | 41.3 ms |
| 首帧 Private | 61.43 MB |
| 空闲 Private | 62.62 MB |
| 空闲 Working Set | 83.90 MB |
| 外部采样 Private 峰值 | 72.55 MB |
| TSF | ready |

结论：按 M0 约定的 Private 口径，10 MB 文件打开后 62.62 MB，满足
≤80 MB 目标；微软拼音可用。若把“RSS ≤80 MB”严格理解为 Working Set，
当前 83.90 MB 超出 3.90 MB，仍需在 1920×1080 基准机上复核。
`target/m1-1mb/nib-1mb.txt` 另行验证 TSF ready、首帧 178 ms、
Private 27.95 MB。

## 4. 30 分钟连续编辑

脚本：`scripts/soak_m1_background.ps1`

| 指标 | 结果 |
|---|---:|
| 实际时长 | 1,815.36 s（30 min + 15 s 关闭宽限） |
| 编辑 tick | 42,672 |
| 渲染帧 | 46,531 |
| render p50 / p95 | 11.256 / 15.960 ms |
| Private 范围 | 18.13–33.66 MB |
| 最终 Private | 33.69 MB |
| Working Set 峰值 | 62.39 MB |
| 无响应/崩溃 | 0 |

后台 soak 直接向 Nib 窗口投递编辑消息，不抢前台焦点，覆盖字符插入、
退格、换行、上下移动、TSF 同步和 D2D 重绘。另有一次 2 分钟前台输入，
覆盖微软拼音组合、退格、撤销/重做、查找和保存。

证据：`docs/metrics/m1-soak-result.json`、`docs/metrics/m1-soak-summary.json`、
`docs/ui/m1-soak-final.png`、`target/m1-soak/background-soak.log`。

## 5. 编辑闭环冒烟

同一组脚本在浅色和暗色各跑一次：

```text
after_insert=abc\nhello\ndef\n
after_undo=abc\n\ndef\n
after_redo=abc\nhello\ndef\n
after_paste=abc\nhello\nhello\ndef\n
after_paste_undo=abc\nhello\n\ndef\n
```

Ctrl+F 输入 `def` 后 Enter 命中，Escape 关闭查找栏，状态栏显示
`已选 3`。截图：`docs/ui/m1-light.png`、`docs/ui/m1-dark.png`。

## 6. 工程检查

- `cargo fmt --all -- --check`：通过。
- `cargo clippy --workspace --all-targets -- -D warnings`：0 error；
  `nib-ui` 的 Slint `easing` 公共 API 警告仍存在。
- `cargo test --workspace --release`：17 个测试通过
  （nib-app 7、nib-core 5 + 2、nib-ui 3）。
- 冷启动 5 轮（ShellExecute、shell、热缓存）：p50 305.8 ms、
  p95 392.1 ms、最快 248.3 ms，仍高于 200 ms 目标，属于已接受的
  M1 技术债。
- `cargo bench --workspace`：
  - `line_text at 50k`：274.11 ns，较基线 −22.59%；
  - `position_to_char at 50k`：89.63 ns，较基线 −20.72%；
  - `viewport scroll by one row`：11.302 µs，较基线 +9.78%，
    未超过 10% 回归线，但已接近。
- release 二进制：`target/release/nib-app.exe`，598,016 B（0.57 MiB），
  SHA-256 `7E9B2C0A93E449852356C37724C63F3AC2D9C6EF8436B0E06495FBB929607F81`，
  Authenticode `NotSigned`。

## 7. 结论与缺口

M1 已达到“可用编辑器”：真实文件、真实输入、保存、撤销、查找、暗色、
100 MB 只读和 10 MB 编辑均有 release 证据。不得把以下项目当作已完成：

- 100 MB Private 146 MB，轻量内存预算未达成；
- 超过 16 MB 的文档关闭 IME，超过 50 MB 只读；
- 无标签页、多光标、regex 替换、语法高亮；
- 查找在 100 MB 上未做性能验收；
- 无滚动条拖拽、水平滚动、无障碍桥；
- 未签名、未制作安装包；
- M1 截图只覆盖 150%，未重跑三档 DPI 自动采样。

完整缺口见 `docs/known-gaps.md`。
