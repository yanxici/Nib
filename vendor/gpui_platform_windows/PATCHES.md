# `vendor/gpui_platform_windows` 补丁基线与同步说明

## 上游基线

| 项 | 值 |
| --- | --- |
| 上游 crate | `gpui_platform_windows`（版本 `0.3.0`，Apache-2.0，源仓库 `https://github.com/zed-industries/gpui`） |
| 覆盖入口 | 根 `Cargo.toml` 的 `[patch.crates-io]` |
| 文件对比 | 目录共 20 个文件（`Cargo.toml`、`LICENSE-APACHE` 与 18 个 `src/*.rs`）；其中 **14 个与上游完全一致**，仅 `src/direct_write.rs`、`src/events.rs`、`src/graphics.rs` 与 `src/clipboard.rs` 存在差异 |
| 补丁重建校验 | 上游 `0.3.0` 源码依次应用下方 4 个 LF 补丁（`0001`–`0004`）后，与当前 `vendor/gpui_platform_windows/src/` 内容一致（`git -c core.autocrlf=false apply`） |

> 禁止继续往 `vendor/gpui_platform_windows/` 中添加与平台窗口/字体渲染/剪贴板可靠性无关的业务逻辑。

## 补丁清单

### 0001 — ClearType 渲染参数限幅与对称抗锯齿模式

- 文件：`patches/0001-cleartype-clamp-and-rendering-mode.patch`（129 行）
- 改动内容：
  1. 在 `system_font_rendering_params()` 中对 DirectWrite 参数做有限值校验与区间钳位：
     - `clamp_gamma`: `[1.8, 2.2]`（默认 `1.8`）
     - `clamp_grayscale_contrast`: `[0.40, 0.65]`（默认 `0.55`）
     - `clamp_subpixel_contrast`: `[0.25, 0.50]`（默认 `0.45`）
  2. 在 `rendering_mode()` 中固定返回 `(DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC, DWRITE_GRID_FIT_MODE_DEFAULT)`，避免小字号 UI / CJK 回退到仅水平平滑的 1D `NATURAL` 模式。
  3. 单测：`test_clamp_rendering_params_caps_extreme_cleartype_values`。
- 上游化建议：通用性强，可独立作为 PR 提交至 `zed-industries/gpui`（提议默认安全限幅或提供应用层渲染参数覆盖 API）。

### 0002 — CJK 回退字体优先表与请求字重保留

- 文件：`patches/0002-cjk-fallback-and-requested-weight.patch`（253 行）
- 改动内容：
  1. 定义 `PREFERRED_CJK_FALLBACKS`（`PingFang SC`、`HarmonyOS Sans SC`、`MiSans`、`Noto Sans SC`、`Source Han Sans SC`、`Source Han Sans CN`）与严格限定 CJK / 全角块（起点 `>= 0x2E80`）的 `CJK_UNICODE_RANGES`。
  2. 新增 `build_default_cjk_fallback()` 并挂入 `DirectWriteState.default_cjk_fallback`（含系统字体集合刷新时的重建），仅在未显式指定 `fallbacks` 时作为默认回退链。
  3. 在 `FontInfo` 记录 `requested_weight: DWRITE_FONT_WEIGHT`，在 `CreateTextFormat` 与 `SetFontWeight` 中沿用请求字重而非 `font_face.GetWeight()`，保留 Medium/Semibold 等混排字重语义。
  4. 单测：`test_cjk_fallback_ranges_exclude_ascii_and_layout_mixed_cjk_weights`。
- 上游化建议：硬编码偏好字体表偏产品定制，建议向上游提议支持按 `DWRITE_UNICODE_RANGE` 注入自定义回退链，合并后将字体列表移回 Nib 自身代码。

### 0003 — 窗口最小化时触发 DXGI GPU 显存整理

- 文件：`patches/0003-trim-gpu-memory-on-minimize.patch`（25 行）
- 改动内容：
  1. 在 `src/events.rs` 处理 `SIZE_MINIMIZED` 时调用 `renderer.trim_gpu_memory()`，提示 D3D11/DXGI 驱动释放临时与暂存显存。
  2. 在 `src/graphics.rs` 的 `unavailable` 占位实现中补充 `trim_gpu_memory(&self)`（无 `d3d11` feature 时保持编译通过）。
- 上游化建议：可配合 `gpui_renderer_d3d11` 的 `IDXGIDevice3::Trim()` 一并向上游提交。

### 0004 — `OpenClipboard` 瞬态占用重试

- 文件：`patches/0004-clipboard-open-retry.patch`（32 行）
- 改动内容：
  1. 在 `src/clipboard.rs` 的 `ClipboardGuard::open()` 中，对 `OpenClipboard(None)` 失败最多重试 20 次，每次退避 `1..=3 ms`（应对 Windows 剪贴板历史、防病毒扫描或并发测试引起的短暂锁定）。
- 上游化建议：通用 Windows 稳定性修复，可直接向上游提交 PR。

## 升级与同步流程

1. 先核对新版本 `gpui_platform_windows` 源码与当前 `vendor/` 的差异：
   ```bash
   diff -rq --strip-trailing-cr "$UPSTREAM/src" vendor/gpui_platform_windows/src
   ```
2. 若新版本仍为 `0.3.0`，先用 `git -c core.autocrlf=false apply` 在临时目录验证本目录 4 个补丁仍可无冲突重建 `src/`；若跨版本升级（如 `0.3.1+` / `0.4`），基于新上游源码逐个 rebase `0001`–`0004`。
3. 回归验证：从仓库根目录运行 `cargo test -p gpui_platform_windows`（含 `-- --test-threads=1`），核对 `test_clamp_rendering_params_caps_extreme_cleartype_values`、`test_cjk_fallback_ranges_exclude_ascii_and_layout_mixed_cjk_weights` 与 `test_clipboard` 稳定通过，并人工截图核对中文 UI 混排（`Segoe UI` 与 CJK 回退字体；确认 ASCII、箭头、制表符、Emoji 未被劫持）。
4. 退出策略：当上述能力均已进入上游发布版本并被 `gpui-kit` 吸收后，删除根 `Cargo.toml` 的对应 `[patch.crates-io]` 项与整个 `vendor/gpui_platform_windows/` 目录。
