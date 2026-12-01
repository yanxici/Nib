# Nib M2 报告：多文档与编辑体验

日期：2026-12-01  
运行时：**Win32 + Direct2D/DirectWrite + TSF**  
结论：M2 功能闭环通过真实窗口冒烟；浅色/暗色截图、regex 基准和
多光标编辑基准均已归档。标签栏溢出、侧栏文件树和大文件查找仍是已知缺口。

## 1. 交付范围

- 多标签：新建、关闭、切换、脏标记、逐标签保存滚动位置。
- `Ctrl+T` 新建、`Ctrl+W` 关闭、`Ctrl+Tab` / `Ctrl+Shift+Tab` 切换。
- 最近文件保留 8 个，真实数据可点击打开。
- 会话保存到 `%APPDATA%\Nib\session.toml`，重启恢复文件、顺序和活动标签。
- `WM_DROPFILES` 拖放打开；已打开路径去重并切到现有标签。
- 外部修改检测：1.5 s 轮询时间戳和长度；无修改时询问重新加载，有未保存
  修改时只警告，不覆盖缓冲区。
- 查找/替换：字面量与 regex、大小写、全词；regex 替换支持 `$1` 捕获组。
- 多光标：`Alt+点击` 添加/取消光标，`Alt+拖动` 列选择；插入、退格、
  删除、四向移动和一次撤销均为单个事务。
- 列选择支持复制、剪切、粘贴/输入、退格和删除。
- `()`、`[]`、`{}` 括号匹配，最多扫描前后 20,000 字符，品牌绿下划线。
- Enter 自动复制行首缩进；行尾为 `{ [ (` 时额外缩进 4 空格。
- Tab 插入 4 空格；Shift+Tab 反缩进最多 4 个空格或一个 Tab。

## 2. 真实窗口冒烟

脚本：`scripts/smoke_m2.ps1 -Theme light|dark`  
环境：Windows 11 26200，窗口 1280×720 逻辑尺寸，150% 缩放，DPI 144。

浅色与暗色各跑一遍，磁盘结果一致：

| 场景 | 结果 |
|---|---|
| 字面量全部替换 | `alpha` → `omega`，3 处 |
| 多光标插入 | 3 个光标各插入 `X`，一次撤销全部移除 |
| 列选择替换 | `abcXXX/abcYYY/abcZZZ` → `QXXX/QYYY/QZZZ` |
| regex 捕获组替换 | `user42@example.com` → `mail:42@example.com` |
| 拖放打开 | 新标签出现并激活 |
| 外部修改 | 检测到 `#32770` 确认框，确认后重新加载 |
| 会话恢复 | 6 个文件写入 session，重启后恢复 |

证据：

- `docs/metrics/m2-smoke-light.json`
- `docs/metrics/m2-smoke-dark.json`
- `docs/ui/m2-tabs-light.png` / `m2-tabs-dark.png`
- `docs/ui/m2-find-light.png` / `m2-find-dark.png`
- `docs/ui/m2-find-regex-light.png` / `m2-find-regex-dark.png`
- `docs/ui/m2-multicursor-light.png` / `m2-multicursor-dark.png`
- `docs/ui/m2-column-light.png` / `m2-column-dark.png`
- `docs/ui/m2-brackets-light.png` / `m2-brackets-dark.png`
- `docs/ui/m2-drop-light.png` / `m2-drop-dark.png`
- `docs/ui/m2-restored-light.png` / `m2-restored-dark.png`

## 3. 基准

release + Criterion，120,000 行合成源码约 8.7 MB：

| 基准 | 时间 |
|---|---:|
| 字面量查找（无命中，全量扫描） | 12.811 ms |
| regex 查找（命中 10,000 条上限） | 3.140 ms |
| regex 捕获组全部替换 | 57.012 ms |

100,000 行、20 个光标、一次插入 + 撤销：

| 基准 | 时间 |
|---|---:|
| 20-cursor insert and undo | 7.425 ms |

原始输出：
`docs/metrics/m2-bench-search.txt`、`docs/metrics/m2-bench-editing.txt`。
这组数据作为后续 milestone 的 M2 基线；下一次同机测量若回归超过 10%
视为失败并回查。

## 4. 自动化检查

- `cargo fmt --all -- --check`：通过。
- `cargo clippy --workspace --all-targets -- -D warnings`：通过；
  仅保留 Slint `easing` 公共 API 的既有构建警告。
- `cargo test --workspace`：27 个测试通过
  （nib-app 13、nib-core 9 + 2、nib-ui 3、其余 0）。
- release 二进制：1,916,928 B（1.83 MiB），SHA-256
  `1E012A89C79F5E1F9C903909CD1B66DD1B4AB4B9B87F25E4BC5CCD36B79C78C2`，
  Authenticode `NotSigned`。加入 regex 后体积相对 M1 的 598,016 B 增长，
  M4 继续分析安装包体积。

## 5. 已知限制

- 标签过多时只渲染放得下的标签，没有横向滚动或溢出菜单。
- 侧栏文件树仍是视觉数据；最近文件已接真实会话。
- 查找高亮最多 10,000 条；超过 32 MB 的文档只能查找，不能替换。
- 多光标换行仍走普通换行，自动缩进只在单光标下完整生效。
- 多光标编辑通过整份 TSF 同步，尚未单独测 10 MB 文档的逐键延迟。
- 撤销仍是线性栈，不是 undo tree。
- 100 MB 查找性能未作为 M2 门禁；当前只读路径仍限制替换。

完整列表见 `docs/known-gaps.md`。
