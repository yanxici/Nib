# Nib P0 + P1 实施与验收报告

日期：2026-12-02  
工作区：`D:\Nib`，基线提交 `c31a3f4`（与 `origin/main` 同步，未提交新 commit）  
运行环境：Windows 11 26200，i5-1340P，16 逻辑处理器，1280×720 逻辑窗口，
系统缩放 150%，共享桌面  
结论：P0-1～P0-4、P1-1～P1-4d 均已实现并接入真实 UI；最终 Rust 测试
113 项通过。冷启动 p50 ≤200 ms 仍未达标；100 MB 进程到首帧在
239–374 ms 间波动，不能宣称稳定通过。其余已知缺口见第 6 节。

## 1. 功能清单

### P0-1 编码与 EOL

- `Encoding` 支持 UTF-8、UTF-8 BOM、UTF-16 LE、UTF-16 BE、Windows ACP
  （中文 Windows 为 CP936/GBK）和 GB18030；`LineEnding` 支持 LF、CRLF、CR。
- 检测结果包含 encoding、line_ending、had_bom、mixed_line_endings；BOM
  优先，无 BOM 时严格 UTF-8 → ACP → GB18030，并用 NUL/控制字符比例过滤
  伪文本。
- 状态栏显示编码与 EOL；编码菜单支持以指定编码重新打开、转换编码、
  另存为指定编码、BOM 开关和 EOL 转换。
- 有损转换先确认；保存使用同目录临时文件 + 原子替换，失败保留原文件。
- >50 MB 继续只读 mmap，不在打开时全量解码；大文件编码转换和可编辑模式
  按范围禁用。

### P0-2 自动备份与崩溃恢复

- `backup.rs` 在数据目录 `backup/` 下保存 manifest + content；id 为
  `timestamp-pid-counter`，无 uuid 依赖。
- 只备份 dirty 且可编辑文档；编辑后防抖约 2–3 秒、最长约 30 秒一次；
  单 `nib-backup` worker；同 revision 不重复写；失败只记录一次。
- 启动扫描恢复；恢复为 dirty 标签；原路径存在则绑定，外部冲突时提示，
  不自动覆盖；保存/正常关闭后清理；按路径保留最多 3 份或 7 天。

### P0-3 跨文件查找与替换

- `file_search.rs`：generation 取消、后台搜索线程、include/exclude glob、
  symlink 环保护、二进制/超大/无权限跳过、编码检测、流式结果、10,000 条
  上限和 truncated 标记。
- 结果面板显示路径、行号、列号、预览；支持键盘导航、Enter 跳转、Esc 取消。
- 替换先 dry-run；写盘前重新读取并校验时间戳；只读/编码不兼容文件拒绝；
  临时文件 + 原子替换，并保留可恢复副本。

### P0-4 软换行

- `wrap.rs` 保存每逻辑行 visual count、hidden 标记和分块前缀索引，不保存
  全文 `Vec<VisualLine>`；字符宽度单位兼容 CJK、全角、emoji。
- `nib-wrap` 后台构建，宽度变化防抖；只渲染可视 visual row。
- 行号只在逻辑行首段显示；当前行高亮覆盖所有分段；开启后隐藏水平滚动条
  并重置 `scroll_x`；关闭后恢复水平滚动。
- 光标上下移动按 visual row，Home/End 保持逻辑行语义；>50 MB 只读文档
  禁用软换行并提示。

### P1-1 代码折叠

- `nib-syntax` 有独立 fold 请求/响应；后台解析完整文件，仅 ≤16 MB 启用；
  `FoldRange { start_line, end_line, kind, depth }` 按 revision/language 缓存。
- 每标签 `FoldState`；gutter 点击折叠/展开；折叠全部/展开全部；光标、
  搜索命中、转到行自动展开。
- 统一布局为逻辑行 → 折叠过滤 → 软换行 → visual rows。折叠不修改文本、
  撤销栈或字符偏移。
- 本轮修复折叠渲染缺口：可视行遍历现在在每个逻辑行边界重新用
  `WrapIndex::line_for_row` 映射，折叠隐藏行不再被顺序 `line += 1` 画出来。

### P1-2 内置语言与 UDL

- 新增 HTML、CSS、XML、YAML、Shell/Bash、Java、C#、Go、SQL、PHP；
  加原有语言共 20 种内置语言。
- 每种新增 grammar 都有检测、解析和高亮单元测试；SQL 使用 344 KB 内置
  grammar，避免 46.9 MB 的 `tree-sitter-sequel` parser。
- `language.rs` 统一管理内置语言与数据目录 `languages/*.toml` UDL；UDL
  懒加载，支持注释 token、关键字/类型/常量、字符串定界符、数字高亮和
  简单折叠；错误配置回退 Plain Text 并提示一次。

### P1-3 编辑效率命令

- `Action` 从 14 个扩展到 48 个，全部有唯一 key、label、默认快捷键，
  可重绑并通过命令面板执行。
- 支持行/块注释切换、复制/删除/上移/下移行、排序/去重/裁剪行尾、
  大小写转换、合并行/拆分选择、自动闭合括号引号、当前文档词补全、
  Tab 宽度与空格/Tab 缩进。
- 多光标行操作作为单事务；自动闭合只由直接键入触发，粘贴/IME/程序化插入
  不触发；词索引后台防抖构建，不接 LSP。

### P1-4a 打开文件夹

- 新增“打开文件夹”动作和文件夹选择器；文件树根目录由用户选择。
- `Session.workspace` 持久化并恢复；文件树继续懒加载，不做全量索引。

### P1-4b 标签页管理

- 标签拖拽排序、横向滚动、全部保存、全部关闭、关闭其他、重开最近关闭。
- 未保存关闭继续使用统一应用内确认对话框。

### P1-4c 同进程多窗口

- `main.rs` 新增 `SharedUi { settings, recent, epoch }` 与
  `SharedUiRef = Rc<RefCell<SharedUi>>`；所有窗口共享同一份设置、主题、
  快捷键和最近文件，不复制 Settings。
- 新增 HWND/App 注册表；消息循环按 `MSG.hwnd` 的 `GWLP_USERDATA` 路由，
  `WM_DESTROY` 只注销当前窗口，最后一个窗口销毁后退出。
- `App::open_new_window()` 按需创建新 HWND；启动时不预热。每个窗口独立
  持有 `Document`、`tabs`、会话和备份状态。
- 设置修改统一走 `persist_settings()`：更新共享状态、写入一次
  `settings.toml`、用 `NIB_SHARED_CHANGED = WM_APP + 3` 广播其他窗口。
- 新快捷键：`Ctrl+Shift+N` 新建窗口，`Ctrl+Shift+Right` 右分屏，
  `Ctrl+Shift+Down` 下分屏，`Ctrl+Alt+P` 切换活动 pane，
  `Ctrl+Alt+Backslash` 关闭分屏。

### P1-4d 分屏

- `Document` 新增 `ViewSnapshot { cursor, anchor, preferred_column,
  extra_cursors }`、`view_snapshot()`、`restore_view()`；只恢复视图状态，
  不复制文本、不触碰 revision/undo/redo。
- `TabSlot` 持有唯一 `Document`、`[PaneState; 2]`、`active_pane`、
  `split` 和共享 `fold`。`PaneState` 保存 top_line、scroll_x、
  max_content_px、wrap、wrap_index 和 ViewSnapshot。
- `render.rs` 新增 `SplitAxis`、`SplitPaneView`、`SplitView`、
  `EditorRect` 和 `draw_editor_region()`；两个 pane 共享 Document、
  撤销栈、语法解析结果和折叠范围，各自拥有独立视图、选择和滚动。
- 支持水平/垂直分屏、点击或滚轮切换活动 pane、活动边框、
  TSF 光标定位、关闭分屏。关闭时若活动 pane 是右侧/下侧，会把其视图
  提升为主视图。
- 分屏 + 软换行：两个 pane 的 wrap index 在分屏时克隆，编辑后对小型文档
  做增量同步；大文件/折叠状态回退到活动 pane 已校验的索引，仍按 visual
  row 映射并排除隐藏行，不在 UI 线程全量重排。

## 2. 数据结构与线程模型

- **文档与视图分离**：`Document` 保留文本、路径、编码、EOL、undo、dirty；
  `ViewSnapshot`/`PaneState` 保存光标、锚点、preferred column、额外光标、
  top visual row、scroll_x 和 wrap。
- **共享布局**：`WrapIndex` 为每逻辑行 visual count + 512 行分块前缀；
  `FoldState` 共享折叠区间，`PaneState` 只保存各自折叠后的 visual row。
- **后台线程**：`nib-syntax` 负责可视高亮，`nib-fold` 负责完整文件折叠，
  `nib-wrap` 负责软换行索引，`nib-backup` 负责备份，文件搜索使用独立
  后台线程。所有请求带 generation/revision，旧结果被丢弃；线程数有上限，
  不按文件/标签/面板各开线程。
- **多窗口**：同进程、同 UI 线程、共享设置对象；窗口之间不复制 Settings，
  避免多份写回冲突。

## 3. 性能与资源

### 100k 行（2.85 MB Rust）

| 指标 | 目标 | 基线 | 本轮实测 | 结论 |
|---|---:|---:|---:|---|
| 连续输入 key p95 | ≤16 ms | 8.7–13.2 ms | 10.77 ms | 通过 |
| 连续输入 input render p95 | ≤8 ms | 5.3–7.8 ms | 7.54 ms | 通过 |
| 滚动 render p95 | ≤16 ms | 9.2–9.5 ms | 9.08 ms | 通过 |
| 滚动 render p50 | — | — | 6.73 ms | — |

滚动数据来自 `measure_m3.ps1 -SkipTyping`（110,001 行）；输入数据来自
同脚本完整运行。另一次完整运行的整体 render p95 为 10.78 ms，仍在预算内。

### 100 MB 只读

| 指标 | 目标 | 本轮实测 | 结论 |
|---|---:|---:|---|
| `Document::open` | ≤30 ms | 7.49 ms（受控滚动）/ 5.77 ms（翻页） | 通过 |
| 进程到首帧 | ≤300 ms | 239.2 ms（受控滚动）/ 374.1 ms（翻页） | 不稳定 |
| 打开完成到首帧 | ≤300 ms | 33.1 / 42.6 ms | 通过 |
| 受控滚动 render p95 | ≤16.7 ms | 10.22 ms | 通过 |
| 受控滚动帧间隔 p95 | ≤16.7 ms | 11.30 ms | 通过 |
| 空闲 Private | ≤80 MB | 19.14–19.43 MB | 通过 |

说明：`smoke_m1_100mb.ps1` 默认翻页模式的 `frame_p95=79.432 ms` 是整页
跳转口径，不作为受控滚动门禁；受控滚动使用
`-ScrollOnly -ScrollSteps 300`。100 MB 进程到首帧此前多次出现
318–334 ms；本轮受控滚动为 239.2 ms，但翻页模式为 374.1 ms，因此
明确标记为不稳定，不宣称通过。

### 冷启动（20 次）

| 指标 | 目标 | 本轮实测 | 结论 |
|---|---:|---:|---|
| 冷启动 p50 | ≤200 ms | 275.53 ms（前一轮 268.22） | 失败 |
| 冷启动 p95 | ≤200 ms | 312.42 ms（前一轮 278.79） | 失败 |
| 冷启动最快/最慢 | ≤200 ms | 258.46 / 566.09 ms | 失败 |
| `pre_main` p50 | 观察项 | 120.93 ms | — |
| 窗口创建 p50 | 观察项 | 50.99 ms | — |
| D2D render target p50 | 观察项 | 121.46 ms | — |

两次最终轮 p50 分别为 268.22 / 275.53 ms；相比约 314 ms 的早期 p50
有下降，但离 200 ms 目标仍有约 68–76 ms。
剩余成本主要在 Windows 加载、窗口创建和 D2D/DWrite target 初始化；
未采用 GDI 假首帧等降级方案。

### 内存

| 场景 | Private |
|---|---:|
| 空载 | 18.41 MB |
| 10 MB 可编辑 | 34.55 MB |
| 100 MB 只读 | 19.14–19.43 MB |

### 二进制体积

| 项目 | 体积 |
|---|---:|
| 历史 v0.1.3 release exe | 11,411,968 B |
| 上一轮 P0/P1 exe | 23,120,896 B |
| 本轮 release exe | 23,176,704 B |
| 相对上一轮 | +55,808 B（约 +0.24%） |

本轮 exe SHA-256：
`588909DFD1FC4EF8CF1D61737738A620DDD356708BA8A9887528EE1EB9F0F520`。
增量主要来自 C#、PHP、Bash 等 tree-sitter grammar；SQL 已使用小 grammar。

## 4. 验证命令与结果

以下命令在本轮最终代码上全部通过：

```powershell
$env:Path="C:\Users\yuzhu22\.cargo\bin;$env:Path"
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\ci.ps1 -SkipBench
```

测试总数 **113 passed**：

- `nib-app`：90
- `nib-core`：11 + 2
- `nib-syntax`：7
- `nib-ui`：3

冒烟与测量：

- `smoke_m1_edit.ps1`：通过（设置 `NIB_NO_BACKUP=1`、`NIB_NO_SESSION=1`）。
- `smoke_m1_100mb.ps1`：通过；受控滚动与翻页结果见第 3 节。
- `smoke_m2.ps1`：replace/multicursor/column/regex/dropped tab/session
  restore 通过。`external_dialog` 字段仍按原生 `#32770` 窗口检测，而应用
  已统一为应用内对话框，因此该字段为 `false`；外部修改逻辑由
  `document::tests::detects_and_reloads_external_changes` 覆盖，未把该字段
  虚报为通过。
- `smoke_m3.ps1`：旧 10 种语言亮暗共 20/20 截图通过；新增 10 种语言由
  `parses_and_highlights_all_shipped_grammars` 等单元测试覆盖，尚未纳入
  截图矩阵。
- `smoke_m4.ps1`：`palette_rebound=true`，主题、字号、行宽通过；48 个
  快捷键全部写入 `settings.toml`。
- `smoke_m4_sidebar.ps1`：拖拽、夹取、持久化通过。
- `smoke_p1_windows_split.ps1`：启动时 1 个 HWND，`Ctrl+Shift+N` 后同进程
  2 个 HWND；第二窗口独立未命名文档；主题同步；右/下分屏、独立滚动、
  pane 切换、关闭分屏截图通过。
- `smoke_p1_split_wrap_fold.ps1`：折叠隐藏行、双 pane 软换行、分屏组合、
  独立滚动、活动 pane 切换截图通过。
- `measure_m4_startup.ps1`：20 次，结果见第 3 节，冷启动未达标。
- `measure_m4_memory.ps1`：空载/10 MB 结果见第 3 节。

新增单元测试：

- `document::tests::view_snapshot_restores_selection_without_touching_undo_or_text`
- `tests::shared_window_settings_have_one_writer_and_isolated_documents`
- `tests::split_panes_keep_independent_view_state_and_share_one_document`
- `tests::split_wrap_index_and_fold_hidden_lines_do_not_mutate_text`
- `tests::cloned_wrap_indexes_follow_the_same_edit`
- 既有 `wrap`/`fold` 测试继续覆盖隐藏行映射、折叠区间合并和编辑应用。

截图证据：

- `target/p1-window-split-smoke/`：多窗口、右/下分屏、独立滚动、关闭分屏。
- `target/p1-split-wrap-fold-smoke/`：折叠 + 双 pane 软换行 + 独立滚动。
- `docs/ui/`：M3/M4 亮暗主题、设置、侧栏截图已用最终二进制重跑。

## 5. 修改文件

主要源码：

- `crates/nib-app/src/main.rs`：多 HWND 注册表、SharedUi、PaneState、
  分屏、设置广播、折叠/换行渲染修复。
- `crates/nib-app/src/render.rs`：SplitAxis/SplitPaneView/SplitView、
  EditorRect、draw_editor_region、分屏绘制。
- `crates/nib-app/src/document.rs`：ViewSnapshot、编码/EOL、行操作、
  外部修改检测。
- `crates/nib-app/src/wrap.rs`：分块 WrapIndex、Clone、隐藏行映射。
- `crates/nib-app/src/fold.rs`、`language.rs`、`completion.rs`：
  折叠、语言/UDL、词补全。
- `crates/nib-app/src/backup.rs`、`atomic.rs`、`file_search.rs`：
  备份恢复、原子写、跨文件搜索替换。
- `crates/nib-app/src/settings.rs`、`session.rs`、`tsf.rs`、`dialog.rs`：
  48 个动作、工作区会话、TSF 局部窗口、应用内对话框。
- `crates/nib-core/src/buffer.rs`、`lib.rs`：Rope/Buffer 快照、搜索。
- `crates/nib-syntax/src/lib.rs`、`build.rs`、`Cargo.toml`、`vendor/`：
  新增 grammar、fold worker、按语言高亮。
- `crates/nib-app/Cargo.toml`、`Cargo.toml`、`Cargo.lock`：
  grammar 与依赖。

文档与脚本：

- `docs/p0-p1-report.md`、`docs/known-gaps.md`、`README.md`
- `docs/metrics/p0-startup-final.json`、`docs/metrics/p0-memory-final.json`
- `docs/metrics/m3-source-light.json`、`docs/metrics/m3-languages.json`
- `docs/ui/*.png`（M3/M4 截图重新生成）
- `scripts/smoke_p1_windows_split.ps1`
- `scripts/smoke_p1_split_wrap_fold.ps1`

## 6. 未完成项与风险

1. **冷启动 p50 ≤200 ms 未达标**：本轮 p50 275.53 ms、p95 312.42 ms。
   没有用假首帧或降级渲染掩盖。
2. **100 MB 进程到首帧波动**：受控滚动 239.2 ms，但翻页模式 374.1 ms；
   历史样本也有 318–334 ms，不宣称稳定。
3. **benchmark 旧缺口仍在**：`line_text`、`position_to_char` 等项在共享
   桌面复测中曾超过 10%；本轮未重跑 benchmark 门禁，不能关闭该缺口。
4. **设置页快捷键列表没有独立滚动**：48 个动作可通过方向键选中并重绑，
   但超出面板高度的行不能靠鼠标滚动查看；属于既有设置页布局限制。
5. **分屏最多两个 pane，无 divider 拖动**；需求中的水平/垂直分屏、
   活动 pane 切换和关闭分屏已实现。
6. **新语言未进入 m3 截图矩阵**；已有每语言解析/高亮单元测试，但只有
   原 10 种语言有 UI 截图。
7. **便携包/安装包未重新打包**；README 中的 zip/安装器体积仍是旧版本。
8. **>50 MB 仍只读**；编码转换、可编辑、软换行和分屏按范围禁用。
9. **m2 外部修改字段使用旧原生对话框检测**；应用内对话框路径需要新的
   像素/探针断言，本轮只以单元测试和截图路径说明。

## 7. P2 未实现确认

本轮未实现：完整菜单栏、编辑器右键菜单、通用命令/插件框架、Shell 集成、
文件关联、单实例转发、跳转列表、宏录制/回放、外部工具运行器、打印/预览、
比较/合并、拼写检查、文档地图、函数列表、迷你地图、面包屑、全局符号搜索、
无障碍树、屏幕阅读器、高对比度适配、完整 i18n、样式配置器、自定义/在线
主题、>50 MB 可编辑、文件树新建/重命名/删除/移动、命名工作区、代码签名、
Windows 10 验证、更新通道、LSP、Git、终端、调试器、AI、云同步与协作。

本轮没有 `git commit`，没有创建新分支；工作树仍为未提交修改。
