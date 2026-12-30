# 代码审查报告（Nib 本地编辑器 256 MiB 优化 + WPS 光标向下查找）

审查范围：对照 Portix 4.0.0–4.0.2 引入的编辑器改动，以及本次新增的本地读写保护、WPS 式光标向下查找。

## 已修复问题（按严重程度）

### Critical（数据安全类，已在测试先红后绿中修复）

1. **流式加载中途编辑丢失后续内容**：旧 `append_stream_text` 在用户编辑过标签后把后续分块放进 `pending_append`，但加载结束时从未合并，`done` 时 `tab.stream = None` 直接丢弃尾部数据。
   - 修复：使用补丁 `append_without_undo` 将后续分块静默追加到 Rope 末尾，不移动光标选区、不写撤销栈、不清空用户撤销历史。
2. **部分文件覆盖原文件**：加载中、取消后或流中断留下部分前缀时，旧 `Ctrl+S` 会把前缀写回原文件。
   - 修复：`local_save.rs` 在加载中或存在未完成流前缀时拒绝覆盖原路径（含 Save As 选回原路径），只允许另存到不存在的目标（建议名 `*.partial.txt`）。
3. **外部程序改写磁盘文件后被静默覆盖**：Nib 在内存持有旧文本，外部写入后直接保存会覆盖对方改动。
   - 修复：记录打开/上次保存的 `(len, modified)` 快照；保存前以及临时文件 `sync_all` 落盘后、`rename` 替换原文件前两次核对，不一致拒绝替换并清理临时文件。

### Major（功能与性能类）

4. **超长单行水平滚动范围塌缩为一屏宽**：测宽缓存调用 `range_to_bounds` 计算整行宽度，但 gpui 的 `TextLine::x_for_index` 对窗口化塑形范围之外的偏移返回当前窗口末端宽度（`self.width`），使 10 MB 单行滚动范围只剩几千像素。
   - 修复：`WidthCache::editor_width` 改用 `visible_line_range` 枚举可见缓冲区行，通过 Rope 分块有界前缀采样 + 字节长度推算宽度，并对 `(document_revision, wrap_layout_version, display_map.version, tab_size, char_metrics)` 建两级缓存；拖拽/停顿 160 ms 内不收缩范围。
5. **首次按 F3 连跳两条**：初版实现先 `refresh_find_matches` 定位到光标后第一个匹配，随后立即 `step_find_match(1)` 又前进一步，跳过用户期望的第一条。
   - 修复：查找框未打开时直接 `step_find_match`（内部按光标锚点直接查找），不再预先刷新。
6. **替换文本包含查找词时自我匹配**：例如用 `"foo bar"` 替换 `"foo"`，简单刷新或索引保持会再次选中刚插入的 `"foo"`。
   - 修复：后台替换返回插入文本的精确结束字节 `inserted_end`，编辑器选区设为新插入文本，`open_anchor = inserted_end`，下一次查找/替换从 `>= inserted_end` 继续。
7. **替换结果与工作区撤销快照编辑冲突**：全量替换旧逻辑每命中一次拼接一次全文，5,000 条限制还会漏改后面内容。
   - 修复：128 KiB 窗口流式扫描 + `RopeBuilder` 单次遍历构建新 Rope（后台线程），校验 `document_revision`、`tab.revision`、查询文本/大小写与标签身份后才提交；超过 256 MiB 拒绝且不产生半成品。

### Minor

8. `wrap_job.rs` 中 `install_precomputed_wrap` 的 `Err` 变体携带 296 字节 `PrecomputedWrap` 触发 `clippy::result_large_err`：在闭包内 `map_err(Box::new)` 装箱后再后台释放。
9. `set_plain_rope` 安装快照前先释放旧折行树并复用 `set_value("")` 清理 IME/历史/诊断状态：避免旧行索引、折叠状态或 IME 组合残留在新 Rope 上。

## 有意保留的边界与已知限制

- **本地存储差异**：Portix 4.0 的 `gzip -d` 远端压缩流、EOF 帧、硬链备份与 SFTP 回退属于远端链路能力，未移植到 Nib；Nib 使用本地不可变 Rope 快照 + 64 KiB 有界编码缓冲 + 同目录原子替换 + 二次磁盘戳记校验。
- **只读 mmap 回退查找**：超过 256 MiB 或触发 512 MiB 多标签预算的文件进入只读 mmap 视图，该视图沿用 Nib 原有的「不支持文档内查找」与「单行 8 KiB 预览截断」行为（新代码没有新增只读 mmap 搜索）。
- **超大 Markdown 预览**：Markdown 文件 >512 KiB 默认以源码模式打开；>32 MiB 的源码文档不提供 Markdown 预览切换（提示保持源码模式），避免为百万行文本构建块列表。
- **超 16 MiB 软换行**：默认关闭并提供非阻塞提示条由用户按标签手动开启（不弹模态框打断看日志）。重排超过预算或塑形失败时回退到未折行横向滚动。
- **行宽估算精度**：极长单行（>16 KiB）的滚动条范围按前缀采样比例推算，非逐字形精确值；行内塑形与光标定位本身使用补丁的 `CellIndex` 精确索引。
- **外部文件变更检测粒度**：使用 `(size, mtime)` 元数据核对，极端情况下「同一秒内、字节长度完全不变的外部写入」在粗粒度时间戳文件系统上可能不被识别，保存前不会通过文件锁阻塞其他程序。
