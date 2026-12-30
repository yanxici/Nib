# `vendor/gpui-base` 补丁基线与同步说明

## 上游基线

| 项 | 值 |
| --- | --- |
| 上游 crate | `gpui-base`（版本 `1.0.0`，Apache-2.0，源仓库 `https://github.com/longbridge/gpui-kit`） |
| 覆盖入口 | 根 `Cargo.toml` 的 `[patch.crates-io]` |
| 文件对比 | `Cargo.toml`、`LICENSE-APACHE`、`README.md`、`benches/`、`tests/` 与上游完全一致；仅 `src/` 下文件含下方 5 个补丁 |
| 补丁重建校验 | 上游 `1.0.0` 依次应用 `patches/000*.patch` 后仅差下方「Nib 增量改动」中的 `set_plain_rope` 方法 |
| Portix 许可 | 5 个补丁来自 Portix 4.0.0–4.0.2（MIT，原仓库 `ssh-workbench-upgrade-x`），许可全文附于 `LICENSE-PORTIX-MIT`；上游 `gpui-base` 为 Apache-2.0（`LICENSE-APACHE`） |

## Nib 增量改动

- `src/input/editor/display_map/text_wrapper/async_wrap.rs` 新增 `AsyncWrapSnapshot::extend_known_chars(&HashMap<char, f64>)`：底层 `known_chars` 初始仅来自 `char_widths` 已缓存字符，首次换行时中文弯引号 `“”`、破折号 `—`、省略号 `…` 等不在 `is_cjk_fullwidth_punct` 窄表内的字符会被大量放入 UI 线程慢速回退队列。Nib 在构建快照后用一次测量（按字体/字号缓存）注入常用字符字宽，使这些行直接在后台快速通道完成折行。

- `src/input/base/state.rs` 新增 `EditorState::wrap_font_and_size`（公开当前 `display_map` 的字体与字号，用于换行字宽预热）与 `EditorState::set_plain_rope(Rope, &mut Window, &mut Context<Self>)`：直接安装已在后台构建好的 `ropey::Rope`（用于异步全部替换结果），避免先把整棵 Rope 拍平成 `String`/`SharedString` 再复制一遍。安装时先在后台释放旧折行树、关闭大文件折叠与语法高亮并走原有 `set_value("")` 清理 IME/诊断/历史状态，随后替换 `self.text`、递增 `document_revision` 并同步 `display_map`。
| 隐私门禁配套 | `xtask/src/privacy/rules.rs` 仅豁免精确的 `xmlns="http://www.w3.org/2000/svg"` / `xmlns='http://www.w3.org/2000/svg'` 命名空间属性（`www.w3.org` 未加入 `ALLOWED_HOSTS`） |

> 禁止继续往 `vendor/gpui-base/` 中添加与编辑器大文件/性能/撤回上限无关的业务逻辑。

## 补丁清单

### 0001 — `soft_wrap == false` 恒等 `WrapMap`（零 `LineItem` 元数据内存）

- 文件：`patches/0001-unwrapped-identity-wrap-map.patch`
- 涉及文件：`src/input/editor/display_map/text_wrapper.rs`、`wrap_map.rs`、`display_map.rs`
- 改动内容：
  1. 当 `wrap_width.is_none()` 时不再分配/填充 `SumTree<LineItem>`，以 `unwrapped_ready` 标记恒等映射模式（直接由 `Rope` 提供 O(1) 行数与行区间查询），`line()` / `iter_lines()` 返回 `Cow<'_, LineItem>`。
  2. 以 2 个 `usize` 的 `Cell<Option<(usize, usize)>>` 缓存 `unwrapped_longest_row`：未触及最长行的单处编辑按行差平移并增量更新，触及最长行或批量编辑时置 `None` 懒重算。
  3. `soft_wrap` 从 `false → true` 时按当前 `Rope` 现场构建 `SumTree<LineItem>`；从 `true → false` 时立即丢弃 `self.lines` 并释放临时缓存。
  4. 新增 `DisplayMap::is_unwrapped_identity(&self) -> bool`。
  5. 单测：`unwrapped_identity_mode_skips_line_items_and_toggles_soft_wrap`。
- 上游化建议：通用性极强，可独立 PR 提交至 `longbridge/gpui-kit`。

### 0002 — 新增 `append_without_undo` 与 `clear_undo_history`

- 文件：`patches/0002-append-without-undo-and-clear-history.patch`
- 涉及文件：`src/input/base/state.rs`、`src/input/base/undo_manager.rs`
- 改动内容：
  1. 在 `InputBaseState<M>`（即 `EditorState`）上新增：
     - `pub fn append_without_undo(&mut self, tail: &str, window: &mut Window, cx: &mut Context<Self>)`
     - `pub fn clear_undo_history(&mut self)`
  2. `append_without_undo` 直接在 `Rope` 末尾追加（不把已有 `Rope` 拍平为 `String`），不写撤回栈、不发 `InputEvent::Change`、不重置选区/LSP/滚动位置，仅对追加区间做增量高亮、折叠与 `display_map` 更新，并保留流式期间的用户历史编辑（调用方可显式调 `clear_undo_history`）。空 `tail` 为 no-op；单行带校验/掩码输入保留原有校验路径并恢复选区与滚动偏移。
  3. 在 `UndoManager` 增加 `ignoring(&self) -> bool` 以精确恢复外层 `ignoring` 状态。
  4. 单测：`append_without_undo_preserves_selection_scroll_and_prior_undo`。
- 上游化建议：通用流式加载能力，适合向上游提议 PR。

### 0003 — `UndoManager` 32 MiB 字节预算上限

- 文件：`patches/0003-undo-manager-byte-budget-cap.patch`
- 涉及文件：`src/input/base/undo_manager.rs`
- 改动内容：
  1. 新增 `MAX_UNDO_BYTES = 32 * 1024 * 1024`，按 `old_text.len() + new_text.len()` 跟踪每笔事务及 `undo_bytes` / `redo_bytes`。
  2. 小文件与普通编辑保留完整撤回/重做体验；超过预算时从最早的撤回事务开始驱逐；单笔事务本身超过预算时（如超大 `replace_all`）清空旧历史且不滞留该笔事务，防止双倍文件内存常驻。
  3. 按键合并（coalescing）按合并前后字节差精确更新计数，且超过预算时自动拆分为新事务。
  4. 单测：`default_undo_byte_budget_is_32_mib`、`evicts_oldest_transactions_to_stay_within_byte_budget`、`oversized_single_transaction_drops_history_instead_of_pinning_memory`、`coalesced_typing_tracks_byte_budget_without_drift_or_underflow`。
- 上游化建议：通用防 OOM 改进，可独立 PR 提交。

### 0004 — 自定义滚动条跳过屏外最长行 shaping、`CellIndex` Tab/CJK 支持与超长单行硬上限

- 文件：`patches/0004-skip-longest-row-and-tab-cjk-cell-index.patch`
- 涉及文件：`src/input/base/element.rs`、`src/input/base/long_lines.rs`、`src/input/base/tab_stops.rs`、`src/input/editor/display_map/cell_index.rs`、`src/input/editor/display_map/inline_line.rs`、`src/input/editor/display_map/mod.rs`
- 改动内容：
  1. 在多行未软换行编辑器且已安装 `scrollbar_renderer` 时，跳过每修订对屏外 `longest_row` 的全文 shaping 与 `longest_line_width` 缓存；同时在 `TextAlign::Left && scroll_x < 0` 时保留当前水平滚动下界，防止 `ExtentSettler` 拖拽锁定 / 160 ms 回落保持 / `VIS_PAD_LINES = 2` 场景被 `clamp_horizontal_scroll_offset` 提前拽回 0。
  2. `tab_stops.rs` 新增 `expand_tabs_from(line, base_x, stop)`，确保窗口切片内的制表符仍对齐到整行的绝对制表位。
  3. `cell_index.rs` 新增 `CellAdvance`、`CellWidths::cell_advance`、`CellIndex::build_with_layout`、`CellIndex::window_byte_range`、`CellIndex::glyphs_match` 与 `f64` `(byte, x)` 检查点：保持纯 ASCII 快速路径零开销；支持 `\t` 与统一宽度 CJK 字符（包括非 2:1 的 Windows fallback 字体如 Consolas + 雅黑）；窗口 shaping 逐字形校验，一旦粗体/斜体/fallback 出现像素漂移即回退。
  4. 修复 `starts_are_cells` 在 380 字符 `pairs` 探测上的 `f32` 累计漂移误判（`JetBrains Mono` 在 12/13/16px 下 DirectWrite 累计漂移 `0.01025–0.01245 px`，曾导致整个 `CellWidths::detect` 返回 `None`）：改用单步 `<= CELL_EPSILON` + 累计 `<= max(CELL_EPSILON, expected * WINDOW_TOLERANCE_RATIO)`。
  5. `element.rs` 增加不可突破的 `MAX_FULL_SHAPE_LINE_BYTES = 32 KiB` 硬上限，配合 `inline_line.rs` 的 `InputLine::inline_bounded`：即便遇到 emoji、RTL、比例字体、粗体漂移或 inlay 导致 `layout_windowed_line` 返回 `None`，也绝不把整条超大单行送入平台 shaper（防止 DirectWrite 瞬时分配数百 MiB 并卡死 UI 线程）。
  6. `LongLineCache::begin_frame` 纳入 `tab_stop` 作为缓存键并在窗口切片含 `\t` 时调用 `expand_tabs_from`。
  7. 单测：`expanded_layout_from_aligns_window_tabs_to_full_line_stops`、`tab_and_cjk_lines_compute_exact_positions_and_hit_testing`、`cell_widths_measures_uniform_cjk_and_rejects_mixed_or_zero_tab_stop`、`custom_scrollbar_skips_offscreen_longest_row_and_preserves_scroll_x`、`fallback_line_window_stays_bounded_on_valid_utf8_boundaries` 及 `detects_a_monospace_font_and_rejects_proportional_ones` 漂移/kerning 断言。
- 上游化建议：可拆分为两个 PR（自定义滚动条跳过最长行 shaping；`CellIndex` Tab/CJK 窗口化）。

### 0005 — DirectWrite 等宽容差、后台异步软换行、时间预算回退、内存预算与虚拟化

- 文件：`patches/0005-async-soft-wrap-and-directwrite-monospace.patch`
- 涉及文件：`src/input/base/element.rs`、`src/input/base/state.rs`、`src/input/editor/display_map/display_map.rs`、`src/input/editor/display_map/fold_map.rs`、`src/input/editor/display_map/mod.rs`、`src/input/editor/display_map/text_wrapper.rs`、`src/input/editor/display_map/text_wrapper/async_wrap.rs`、`src/input/editor/display_map/text_wrapper/char_widths.rs`、`src/input/editor/display_map/text_wrapper/monospace.rs`、`src/input/editor/display_map/wrap_map.rs`、`src/input/mod.rs`
- 改动内容：
  1. 修复 `MonospaceWidths::detect` 在 `printable` 探测与 `same_width` 容差上对 Windows DirectWrite（`JetBrains Mono` 等字体约 `0.01 px` 累计 `f32` 漂移）的误判拒绝，并将缓存共享改为 `Arc<MonospaceWidths>`。
  2. 修复 `InputBaseState::set_soft_wrap(true)` 回退到含行号栏的 `input_bounds.size.width` 导致“先错宽折一遍、`prepaint` 再折第二遍”的双倍全量计算，统一使用 `last_layout.text_width - RIGHT_MARGIN`。
  3. 新增 `AsyncWrapSnapshot` / `PrecomputedWrap` / `SyncWrapJob` / `DroppedWrapTree` / `WrapBuildError`：
     - 单文档 `256 MiB` 与工作区 `512 MiB` 的软换行树内存峰值预算：按 `gpui_sum_tree::Node<LineItem>` 真实叶子布局（`2 * TREE_BASE` 内联 `LineItem` 与 `LineSummary` 槽位、75% 典型填充、内部节点与 `Arc` 摊销，64 位下 156 B/行，续行 24 B/行）在分配前预检，并在增量编辑/批替换路径同步对账 `tracked_wrap_bytes`；超 32 KiB / 500 行的已换行大粘贴在 `defer_wrap_recompute` 下 O(1) 转入异步重排，超预算时降级回未换行恒等模式且保留 `edit_rev`/撤销栈/文本完整性。
     - 超长单行（`> 2 KiB` 回退行或比例字体）通过可恢复的 `LongLineWrapCursor` 按 UTF-8 安全块与 UAX #29 字素簇边界暂停/续算（动态扩展跨块前瞻最高至 64 KiB 防止超长组合字符被拆簇，严格检查回退软分隔符后的宽度溢出）。`step_precomputed_fallback` 与 `step_sync_wrap_job` 以 6 ms 切片目标控制每次回调工作量；`<= 2 KiB` 的单条纯 emoji/ZWJ 回退行仍整行完成一次 `wrap_line_item` 后再返回（Windows DirectWrite 实测热态约 5–9 ms，冷态字体预热更高，不作“绝对不超过 6 ms”的硬实时承诺）。
     - `install_precomputed_wrap` 同时校验 `document_revision`、`wrap_layout_version`（字体/字号/Tab/缩进/DPI/inline metrics/font spans）、`scale_bits` 与 `desired_wrap_width`，仅在全部一致时 O(1) 指针交换并将被替换的旧树返回为 `DroppedWrapTree` 供外层串行后台线程释放。
     - 同步与异步宽度/缩进重排统一通过 `top_visible_scroll_anchor` / `apply_scroll_anchor_after_wrap` 保存并恢复视口首可见文本的精确字节偏移锚点。
  4. 新增 `set_defer_wrap_recompute` / `set_wrap_width_observer` 与 `set_font_deferred` / `set_tab_size_deferred` / `set_wrapping_indent_deferred`：>32 KiB 或 >500 行软换行文档在动画/缩放/字体变更期间不阻塞主线程同步重排，且 `last_notified_wrap_width` 始终记录最新视口宽度以避免 `A → B → A → B` 吞掉第二次 `B`。
  5. 为超过 256 个视觉子行的超长折行启用视口虚拟化（`LineLayout` 的 `row_offset` / `byte_offset` / `suffix_rows`），同时为 `FoldMap` 补齐无折叠 O(1) / 有折叠 O(log F) 的 `wrap_row_range_to_display_row_range` 与 `visible_wrap_row_count_in_range`，并将 `offset_to_display_point_with_affinity` 改为二分查找，避免 30 万视觉行单行每帧或光标定位线性扫全段。
- 上游化建议：拆分为“DirectWrite 等宽容差 + `set_soft_wrap` 宽度修正”“异步可取消软换行/预算/动画防抖”和“超长折行视口虚拟化与 O(1)/O(log N) 索引”三个 PR 提交上游。

## 升级与同步流程

1. 核对新版本 `gpui-base` 源码与 `vendor/gpui-base/src` 差异：
   ```bash
   diff -rq "$UPSTREAM/src" vendor/gpui-base/src
   ```
2. 若仍为 `1.0.0`，可在临时目录依次执行 `git -c core.autocrlf=false apply patches/000*.patch` 验证逐字节重建；跨版本升级时逐个 rebase。
3. 跑完门禁：`cargo xtask privacy`、`cargo xtask ui-boundary`、`cargo test -p xtask --locked privacy` 与 `cargo check --workspace --locked`。
4. 退出策略：5 项能力均进入上游并被 `gpui-kit` 吸收后，删除根 `Cargo.toml` 的 `[patch.crates-io].gpui-base` 与整个 `vendor/gpui-base/` 目录。
