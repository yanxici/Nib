# `vendor/gpui_renderer_d3d11` 补丁基线与同步说明

## 上游基线

| 项 | 值 |
| --- | --- |
| 上游 crate | `gpui_renderer_d3d11`（版本 `0.3.0`，Apache-2.0，源仓库 `https://github.com/zed-industries/gpui`） |
| 覆盖入口 | 根 `Cargo.toml` 的 `[patch.crates-io]` |
| 文件对比 | 仅 `Cargo.toml` 与 `src/directx_renderer.rs` 存在差异，其余文件与上游 `0.3.0` 一致 |
| 补丁重建校验 | 上游 `0.3.0` 依次应用 `patches/0001-trim-gpu-memory.patch`（LF）后，与当前 `vendor/gpui_renderer_d3d11/` 内容一致（`git -c core.autocrlf=false apply`） |

## 补丁清单

### 0001 — `D3D11Renderer::trim_gpu_memory()` DXGI 显存整理接口

- 文件：`patches/0001-trim-gpu-memory.patch`（48 行）
- 改动内容：
  1. 在 `Cargo.toml` 中为 `windows` 依赖补充 `Win32_Graphics_Dxgi` feature 以启用 `IDXGIDevice3`。
  2. 在 `src/directx_renderer.rs` 新增 `pub fn trim_gpu_memory(&self)`，通过 `IDXGIDevice3::Trim()` 在窗口最小化时提示驱动回收临时与暂存 GPU 内存（与 `vendor/gpui_platform_windows` 的 `0003-trim-gpu-memory-on-minimize.patch` 配套使用）。
- 上游化建议：通用低开销内存优化，可与 `gpui_platform_windows` 最小化触发补丁一同向上游提交 PR。

## 升级与同步流程

1. 核对新版本 `gpui_renderer_d3d11` 源码差异：
   ```bash
   diff -rq --strip-trailing-cr "$UPSTREAM/src" vendor/gpui_renderer_d3d11/src
   ```
2. 若仍为 `0.3.0`，可在临时目录使用 `git -c core.autocrlf=false apply` 校验 `patches/0001-trim-gpu-memory.patch` 无冲突应用；跨版本升级时基于新上游源码 rebase 该补丁。
3. 回归验证：从仓库根目录运行 `cargo test -p gpui_renderer_d3d11` 与 `cargo build -p nib-desktop`。
4. 退出策略：当上游 `gpui_renderer_d3d11` 原生提供 `trim_gpu_memory()` 后，移除根 `Cargo.toml` 中对应的 `[patch.crates-io]` 项与整个 `vendor/gpui_renderer_d3d11/` 目录。
