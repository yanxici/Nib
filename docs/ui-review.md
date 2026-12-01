# Nib UI Review

最终复核：2026-12-01，Windows 11 26200，i5-1340P，系统缩放 150%。  
运行时：Win32 + Direct2D 软件 DC + DirectWrite + TSF。  
最终截图来自 release 二进制；三档 DPI 图为固定 1280×720 逻辑窗口的
100/125/150% 渲染，不是设计稿。

## 视觉验收

| # | 检查 | 证据 | 结果 |
|---|---|---|---|
| 1 | 标题栏 36 px；最小化/最大化/关闭在右；按钮区可点击 | `m4-dpi-*-100.png`、`m4-dpi-*-150.png` | 通过；hover/danger 仅在源码复核 |
| 2 | 活动栏 44 px；16 px 线性图标；选中态为 1 px 绿线 + 浅底 | 六张 `m4-dpi-*` | 通过 |
| 3 | 侧栏 248 px；1 px 右边框；可拖拽调宽 | 六张 `m4-dpi-*`、源码 | 尺寸/边框通过；“可拖拽调宽”未实现 |
| 4 | 标签 28 px 高、6 px 圆角、1 px 边框；激活/未激活只差背景和边框 | `m2-tabs-*`、`m3-lang-*`、`m4-settings-*` | 通过 |
| 5 | 编辑区白/黑底、13 px 等宽、22 px 行高、行号 ink-3、当前行 select 底 | `m4-dpi-*`、`m3-*` | 通过 |
| 6 | 状态栏 28 px、11 px 字；左右分区清楚 | 六张 `m4-dpi-*`、`m4-100mb-light.png` | 通过 |
| 7 | 一屏最多一个绿色强调源 | 所有最终截图 | 通过；没有大面积绿底或渐变 |
| 8 | 100/125/150% 下 1 px 线清晰 | `ui-check.json` | **36/36 通过** |
| 9 | 浅色/暗色都完整，不是简单反色 | `m4-dpi-light-*`、`m4-dpi-dark-*` | 通过 |

第 3 项不能整项标为通过：侧栏尺寸和分隔线正确，但当前没有拖拽调宽/折叠；
该缺口已写入 `docs/known-gaps.md`。

## 三档 DPI

最终图：

- `docs/ui/m4-dpi-light-100.png` / `m4-dpi-dark-100.png`
- `docs/ui/m4-dpi-light-125.png` / `m4-dpi-dark-125.png`
- `docs/ui/m4-dpi-light-150.png` / `m4-dpi-dark-150.png`

每条边界取样 6 处：活动栏右边、侧栏右边、行号分隔、标题栏底线、
标签栏底线、状态栏顶线。6 张图 × 6 条 = 36 个样本全部为 1 个清晰
物理像素；报告见 `docs/ui/ui-check.json`。

## M1 编辑视图

- `m1-light.png` / `m1-dark.png`：真实文档、当前行、光标、`已选 3`。
- `m1-100mb-light.png`：819,201 行、6 位行号、`100.0 MB 只读`、
  长行右侧裁剪。
- `m1-nowrap.png`：400+ 字符单行不软换行；下一行仍在第 2 个视觉行。

标题栏 hover、关闭 danger hover 未进入自动截图；保留为视觉 caveat。

## M2 多文档与编辑

- `m2-tabs-*`：多标签、脏点、激活态 raised + brand。
- `m2-find-*` / `m2-find-regex-*`：右上查找/替换浮层、计数、选项开关。
- `m2-multicursor-*` / `m2-column-*`：多光标竖线、跨行列选择。
- `m2-brackets-*`：配对括号品牌绿下划线，不改变文字色。
- `m2-drop-*` / `m2-restored-*`：拖放和会话恢复后的稳定布局。

浅色/暗色各一套；功能结果见 `docs/m2-report.md`。

## M3 语法与主题

- `m3-lang-{rust,javascript,typescript,tsx,python,json,toml,markdown,c,cpp}-{light,dark}.png`：
  十种语言双主题共 20 张，状态栏语言正确。
- `m3-scroll-deep-light.png`：第 1045 行仍有完整高亮。
- `m3-syntax-light.png`、`m3-typing-light.png`：真实窗口语法和输入后帧。

语法色保持墨色正文、灰绿注释、祖母绿关键字/常量，没有使用整套彩虹高亮。
暗色主题使用独立 token，不是简单反色。

## M4 设置、命令与发布

- `m4-palette-light.png`：命令面板居中浮层，32 px 行高，过滤与快捷键提示。
- `m4-settings-light.png` / `m4-settings-dark.png`：
  主题、字号、行宽、13 个快捷键；修改即时落盘。
- `m4-palette-rebound-dark.png`：命令面板重绑后从新快捷键打开。
- `m4-editor-dark.png`：暗色编辑区、字号 15、行宽 120 的实际结果。
- `m4-100mb-light.png`：100 MB 只读、IME 关闭、Plain Text。

便携和安装版本的设置均落本地 TOML；窗口视觉不依赖安装方式。

## 未覆盖或未通过

- 侧栏拖拽调宽/折叠未实现。
- 标题栏按钮和标签关闭按钮的 hover 状态没有自动截图。
- 文件树仍是视觉数据，不是完整文件浏览器。
- 标签溢出没有横向滚动或菜单。
- 100 MB 和 100k 连续编辑的流畅度未全部达标，详见
  `docs/m4-report.md` 与 `docs/known-gaps.md`。
- 未做屏幕阅读器、高对比度或 Windows 10 实机视觉复核。

## 结论

颜色、密度、边框、浅/暗主题、三档 DPI 细线和新增浮层达到 Portix 视觉基线；
编辑与发布路径可用。但侧栏调宽、部分 hover 截图和性能门禁仍未完成，
因此不把“全部视觉/性能验收通过”写成已完成。
