# Nib 编辑器优化最终报告（对齐 Portix 4.0.0–4.0.2 + WPS 光标向下查找）

日期：2026-12-30。参考源码：本机 `D:\ssh-workbench-upgrade-x` 标签 `v4.0.0`（18dfc32）、`v4.0.1`（25819d2）、`v4.0.2`（98bced5）。

## 设计取向：本地编辑器与远端编辑器的分工

两者**共用编辑器内核优化**，但文件读写与生命周期按 Nib 的本地磁盘语义设计，不照搬 SSH 传输逻辑：

- **共用内核**（通过 `vendor/gpui-base` 合入 Portix 的 5 组补丁，保留 Apache-2.0 与 MIT 许可文件 `LICENSE-PORTIX-MIT`）：
  - 未开启换行时恒等映射，零 `LineItem` 预建内存；撤销栈 32 MiB 字节预算；
  - `append_without_undo` 流式静默追加（不重置光标/选区、不进撤销栈、不拍平 Rope）；
  - 超长单行窗口化塑形 + 32 KiB 塑形硬切分、Tab/CJK `CellIndex` 精确定位、DirectWrite 等宽 0.01px 容差；
  - 后台异步软换行树（时间切片回退、内存预算、字素/UTF-8 安全断点、锚点保持）。
- **Nib 本地语义**（不移植 `gzip -d`、EOF 帧、SFTP 回退、远端 Tail）：
  - 512 KiB–256 MiB 文件 256 KiB 分块流式加载；2 MiB 以上由编辑器 Rope 单份承载（不常驻整篇 `String` 副本）；
  - 512 MiB 多标签软预算：对正在加载的大文件按整篇预留额度；超出预算的新大文件或 >256 MiB 文件回退只读零拷贝 mmap，并给出提示，不驱逐已打开标签；
  - 本地保存：`local_save.rs` 以不可变 Rope 快照在后台按 64 KiB 有界缓冲编码写入同目录临时文件，`sync_all` 后核对目标 `(size, mtime)` 再原子替换；保存期间的新编辑保持 `dirty`，关闭/重命名/删除/更新安装等待在途保存结束；
  - 流式编辑保护：加载中、取消后、错误中断或后段检测到二进制签名而中止时，禁止用已加载前缀覆盖原文件（含 Save As 选回原路径），可另存为 `.partial.txt`；
  - 第三方外部改写保护：除标签加载快照与保存时磁盘快照比对，提交 `rename` 前再次核对；
  - 换行交互：`>16 MiB` 默认不自动换行（不弹模态框），通过提示条为当前标签手动开启，支持进度与取消；尺寸变化防抖后异步重排。
- **查找替换（本地 + WPS 光标习惯）**：
  - `Ctrl+F` 选词预填，从光标/选区末尾向下找；输入时即时定位光标后首个匹配；
  - `Enter` / `Shift+Enter`、上下按钮、`F3` / `Shift+F3` 相对当前匹配或手动移动后的光标严格向前/向后查找并循环；F3 保持正文焦点；
  - 替换后从插入末尾继续，替换文本含查找词也不自我匹配；
  - 128 KiB 分块扫描（`memmem` + Unicode 折叠含希腊 σ/ς、İ 扩展边界保护）、5,000 条结果窗口 + 2,500 步长稀疏检查点（跨 5,000 上限导航）、检查点二分定位锚点；全量替换 `RopeBuilder` 单次遍历后台构建（上限 256 MiB）。

## 验证结果（本机实测）

| 项目 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | 通过 |
| `cargo test --offline --locked --workspace` | **187 passed / 0 failed**（nib-app-core 49、nib-core 14、nib-markdown 2+15、nib-ui-kit 7、nib-ui 83、nib-desktop 17） |
| `cargo clippy --workspace --all-targets --offline --locked -- -D warnings` | 通过，0 告警 |
| `cargo build -p nib-desktop --profile dist` | 通过，`target/dist/Nib.exe`（与最终源码一致） |

### 256 MiB 真实文件测试（`NIB_TEST_FULL_FILE=1`，64 字节/行含中文与 Tab）

| 配置 | 首块到达 | 整篇加载完成 | 末行编辑 + 原子保存 | 内核峰值工作集 / 私有提交 |
| --- | --- | --- | --- | --- |
| `dist` 优化热态 | **10.2 ms** | **487 ms** | **453 ms** | **356.1 MiB / 340.8 MiB** |
| `dist` 优化首轮 | 41.1 ms | 679 ms | 470 ms | — |
| `debug` 未优化 | 40.0 ms | 12.20 s | 858 ms | 360.3 MiB / 332.3 MiB |

测试对保存后文件逐块读取并与期望字节比对（含最后一行被修改的精确区间）一致。峰值内存两种构建一致，说明没有随未优化代码额外驻留整篇 String。

### 真实窗口冒烟（`target/dist/Nib.exe`，隔离临时 APPDATA、禁用更新检查）

- 普通 Markdown：即时预览渲染正常（截图 `docs/ui/editor-md-live-smoke.png`），正常关闭。
- 24 MiB 日志型文件（273,543 行）：流式完成后状态栏显示「已保存」和「大文件快速模式」，大于 16 MiB 换行提示条出现。
- 鼠标点击工具栏查找按钮打开查找栏，`WM_CHAR` 输入 `NEEDLE_TOKEN_2026`：自动定位到首个匹配 `1 / 31`（第 501 行 `row 500`，截图 `docs/ui/editor-cursor-find-first.png`）；连点两次「下一个」按钮跨到 `3 / 31`（第 18501 行 `row 18500`，截图 `docs/ui/editor-cursor-find-step.png`），文件始终保持「已保存」，最终干净关闭无保存提示。
- 键盘 `Enter` / `Shift+Enter` / `F3` / `Shift+F3` 以及「手动点击别处后再步进」的行为由 `find::wps_cursor_tests` 中基于真实 GPUI `Window` 的 `simulate_keystrokes` 测试覆盖并通过（外部自动化脚本受 Windows 前台焦点锁限制，无法把系统前台焦点交给后台启动的窗口）。

## 仓库状态

改动保留在工作区（未提交），详细审查与遗留边界见 [review.md](review.md)，设计与实施计划分别见 [design.md](../../specs/2026-12-30-editor/design.md) 和 [plan.md](plan.md)。
