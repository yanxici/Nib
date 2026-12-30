# Nib 256 MiB 本地编辑器实施计划

依据已确认的 [设计](../../specs/2026-12-30-editor/design.md)。每项先用目标测试复现，再接入实现；模块独立检查后跑合并验证。每个小项按 2–5 分钟切分，完成代码以右侧路径为准。

|步骤|实现位置（仓库根相对路径）|实现与检查|
|---|---|---|
|1|`crates/nib-ui/src/tests.rs`|用 Start、用户编辑、Chunk(done) 复现尾部缺失，测试取消后迟到事件及保存。|
|2|`Cargo.toml`、`vendor/gpui-base`|接入 1.0.0 原版+Portix 五组补丁，保留许可与补丁清单，检查 Cargo 解析。|
|3|`crates/nib-app-core/src/document.rs`|验证 256 MiB、强制 mmap、延迟二进制和编码识别；将强制只读选择传入预检。|
|4|`crates/nib-app-core/src/document.rs`|`save_file_atomic_chunks(path, chunks, encoding, line_ending)` 共用原子提交；验证 BOM、跨块 CRLF、GB18030、错误清理。|
|5|`crates/nib-ui/src/doc_tab.rs`|`ed.append_without_undo(chunk, window, cx)`；大文本直接读取 `ed.text()`，小文本保留 Markdown 镜像；验证用户撤销与选区。|
|6|`crates/nib-ui/src/workspace.rs`|按标签和在途预留核算预算；取消、迟到结果、部分保存分流；核验并发打开和关闭。|
|7|`crates/nib-ui/src/workspace.rs`|大文本保存快照后台写入，按修订号确认，避免清除较新的编辑。验证读写往返。|
|8|`crates/nib-ui/src` 下查找模块、`workspace.rs`、`doc_tab.rs`|按块扫描、检查点与有界结果；校验修订，测试 Unicode、超过 5,000 命中及替换。|
|9|`crates/nib-ui/src/wrap_job.rs`、`live_view.rs`|加载后异步折行，防抖取消，布局及修订校验、预算回退。测试过期结果和取消。|
|10|`crates/nib-ui/src/hscroll.rs` 及滚动模块|中文字形回退、长行测宽缓存与精确滚动。验证中文、Tab、横向范围。|
|11|`README.md`、`README.en.md`、`crates/nib-ui/src/sample.rs`|同步实际限制。审查完整改动，运行 `cargo test --workspace --locked`、桌面构建及大文件专项验证。|
