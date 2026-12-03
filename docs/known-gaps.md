# Known Gaps

> 本文档基线为 v0.1.0（2026-12-01），部分条目早于 v0.1.1–v0.1.3 的 UI 与交互迭代
> （例如水平滚动、侧栏文件树、统一应用内对话框）。当前功能与限制以 README 和最新提交为准。

当前运行时为 **Win32 + Direct2D 软件 DC + DirectWrite + TSF**。
Slint、winit 和早期 Win32 spike 仅保留为 M0 证据，不是发布运行时。

以下缺口按 2026-12-02 的当前源码 release 与 P0/P1 验收记录更新；
完整清单见 [`p0-p1-report.md`](p0-p1-report.md)。未验证的项目不按通过处理。

## 发布门禁

- 冷启动到首帧 20 次（2026-12-02 最终轮）：p50 275.526 ms、
  p95 312.422 ms、最快 258.457 ms、最慢 566.089 ms，仍未达到
  p50 ≤200 ms；前一轮 p50/p95 为 268.220/278.785 ms。阶段中位数：
  `pre_main` 120.928 ms、`window_created` 50.992 ms、
  `render_target` 121.455 ms。已做 Settings
  单次加载、冷启动并行预取、token 编译期生成和 `/DELAYLOAD`，剩余成本
  主要在 Windows 加载、窗口创建和 D2D/DWrite 初始化。
- 100k 行连续输入（`measure_m3.ps1`，110,001 行）：key p95 10.767 ms、
  input render p95 7.541 ms，均在 ≤16 ms / ≤8 ms 内。滚动单独测量
  （`-SkipTyping`）render p95 9.077 ms，仍低于 16 ms。
- benchmark 门禁仍未通过。`-Affinity 1 -Aggregate median -CooldownSeconds 30`
  的第二次复测有 5 项超过 10%：`find regex` +17.38%、`line_text`
  +16.43%、`position_to_char` +18.58%、`replace regex capture` +11.20%、
  viewport 滚动 +12.89%。把冷却延长到 60 秒后的第三次复测剩余 2 项：
  `line_text` +34.67%、`position_to_char` +26.05%；本轮 `find literal`
  -13.63%、`replace regex capture` -5.34%，其余在 10% 内。同一构建的
  跨轮方向不一致，更像共享桌面争用/降频，但按 10% 规则仍必须标记失败，
  不能在干净基准机复跑前关闭。原始值：`docs/metrics/m4-bench-a.log`、
  `m4-bench-b.log`、`m4-bench-c.log` 与
  `m4-bench-samples-affinity1-{a,b,c}.json`。
- 100 MB 文件空闲 Private 19.14–19.43 MB，已从 146.18 MB 降到预算内；
  `Document::open` 为 5.774–7.490 ms。
- 100 MB 进程到首帧本轮为 239.238 ms（受控滚动）和 374.114 ms
  （翻页），此前多次出现 318–334 ms，不能宣称稳定达标。打开完成到
  首帧为 33.1–42.6 ms。
- 100 MB 受控滚动（`-ScrollOnly -ScrollSteps 300`）：render p95
  10.215 ms，帧间隔 p95 11.298 ms，已达到 16.7 ms。默认翻页模式
  `frame_p95=79.432 ms` 是整页跳转口径，不作为滚动门禁。

## 大文件

- 已移除“超过 8 MB 关闭 TSF”的限制。≤50 MB 的可编辑文档通过光标附近
  局部窗口暴露给 TSF，10 MB 文档和 100k 行文件的状态栏均为 `tsf=ready`。
- 超过 50 MB 的文件自动以只读方式打开，使用 `CreateFileMappingW` +
  `MapViewOfFile` 和稀疏行索引；100 MB 路径关闭 TSF，使用 Plain Text。
  尚未提供手动解除只读的入口。
- 10 MB 文件实测空闲 Private 35.67–37.23 MB，满足 Private ≤80 MB；
  Working Set 为 61.77–66.95 MB。预算按 Private 验收，不把 Working Set
  等同为 Private。
- 稀疏索引前 2,000 行在主线程同步建立，其余行后台补齐；跳到文件尾会
  等待索引完成。尚未做超大文件（>1 GB）压力测试。
- 长行支持水平滚动和按标签独立的软换行；软换行开启时隐藏水平滚动条。
  >50 MB 只读文档禁用软换行。
- 滚动条支持悬停加粗、拖动和点击轨道跳转；滚动入口还包括鼠标滚轮、
  PageUp/PageDown 和光标移动。

## 编辑器

- 标签栏已支持横向滚动与拖拽排序；溢出时以横向滚动为主，没有独立
  下拉菜单，但已不再只有 `+N` 提示。
- 侧栏宽度可拖拽调整，范围 160–420 px，默认 248 px，松手后写入
  `settings.toml`；没有实现折叠。
- 侧栏文件树已接入真实目录，支持单级懒加载、过滤和当前文件高亮。
- 已支持同进程多窗口：窗口共享设置、主题、快捷键和最近文件，各自持有
  独立文档/标签。未实现窗口之间的标签拖拽或会话合并。
- 已支持水平/垂直双 pane 分屏：共享 Document、撤销栈、语法解析和折叠，
  每个 pane 独立滚动/选择/wrap。最多两个 pane，没有 divider 拖动。
- 设置页的快捷键列表没有可见滚动条，但支持鼠标滚轮和方向键滚动；
  48 个动作可选中并重绑。关键词高亮的导入/导出/编辑/重载目前只能鼠标操作。
- 查找/替换在超过 32 MB 的文档上只允许查找，不允许替换；高亮最多
  10,000 条。100 MB 查找延迟尚未作为门禁测量。
- 多光标换行使用普通换行；自动缩进只在单光标路径完整生效。
- 多光标编辑与 TSF 局部窗口共存；窗口重定位和跨窗口编辑已有单元测试，
  但没有 100 MB 只读文档上的 IME 场景。
- 撤销是线性栈，最多 10,000 步；尚未实现 undo tree。
- 状态栏列号按字符计数；CJK 或比例字体的视觉列可能不同。
- 没有无障碍树、屏幕阅读器桥或高对比度模式适配。
- 命令面板和设置页支持键盘导航，但还没有完整的焦点环/辅助技术语义。
- 插件系统与 WASM 宿主未实现，符合 v1 范围；没有在线语法包或主题下载。

## 窗口与渲染

- 没有 Windows 11 Snap Layouts 的 hover 按钮协作；最大化、还原、关闭
  和 DWM 圆角可用。
- 标题栏按钮 hover、关闭按钮 danger hover 已在源码实现，但没有纳入
  M4 自动截图矩阵。
- 默认使用 Direct2D 软件 DC，以保证截图像素和细线稳定；`--render=software`
  保留 Hwnd 软件路径，硬件路径不是默认值。
- 画笔按主题缓存复用，`IDWriteTextLayout` 按行文本/字号/语法版本做
  固定容量缓存；单行未引起滚动或换行变化时只重绘脏行和状态栏。
  跨行编辑、滚动、浮层和字形变化会退回全量重绘。
- 原生 DPI 捕获仅覆盖固定逻辑窗口 1280×720 的 100/125/150% 渲染，
  不是系统跨显示器缩放切换。最终 36/36 条 1 px 边界通过。
- 只在 Windows 11 26200 上验证；没有 Windows 10 实机结果。

## 中文 IME

- 微软拼音在当前 release 上通过内联组合、候选框、空格提交 `你好`、
  退格回退到 `你`、最小化失焦提交。失焦提交在 `WM_ACTIVATE(WA_INACTIVE)`
  前通过 `ITfKeystrokeMgr` 让 IME 处理空格，只有活动组合存在时才执行。
- `GetActiveLanguageProfile` 仍返回零 GUID，测试钩子记录
  `ime_profile_failed 0x80070057`；实际组合和提交不依赖该返回值。
  这是测试诊断噪声，不是发布运行时路径（仅 `NIB_IME_PROFILE=ms-pinyin` 触发）。
- 证据：`docs/metrics/m4-ime-inline-current.log`、
  `docs/metrics/m4-ime-blur-current.log`、
  `docs/ui/m4-ime-inline-current/`、`docs/ui/m4-ime-blur-current/`。

## 打包与安全

- 当前 v0.1.6 release：`target/release/nib-app.exe` 23,585,792 B，
  SHA-256 `54CB6BAF406C3F478EB7917164CCEB5200472770BA8F363BDF4C528C61F6C0B7`。
  历史 v0.1.3 release 为 11,411,968 B；增量主要来自 C#/PHP/Bash 等
  tree-sitter grammar 和关键词高亮使用的 `fancy-regex`。SQL 已改用内置
  344 KB grammar。
- 便携包：`dist/Nib-0.1.6-portable.zip` 3,524,012 B，
  SHA-256 `CC9ED5CA364600FED8166C523EF5FA9F6D5FBFD67C0735259A864AC89C97413A`。
- 安装包：`dist/Nib-Setup-0.1.6.exe` 4,315,556 B，
  SHA-256 `A7F8B00858AE7898D20267F4E9DC82F3883F4098B8138871D55A6DF9580AB162`。
- release 可执行文件和安装包均未签名，Authenticode 为 `NotSigned`。
  已预留 SignTool、证书 SHA-1、PFX 和时间戳环境变量，但本机没有证书。
- 静默安装/卸载退出码均为 0，安装后启动约 532.067 ms，安装目录已删除。
  没有在真正全新机器上验证首次启动、快捷方式、卸载残留和 Windows 10
  安装体验。
- 便携包、安装包均低于 20 MB；没有代码签名，Windows SmartScreen
  可能显示未知发布者。
- `/DELAYLOAD` 已确认实际生效：`shell32.dll`（拖拽 API）、`ole32.dll`
  （COM/TSF 初始化）、`comdlg32.dll`（打开/保存对话框）。
  `dumpbin /dependents` 的 LNK4199 提示不代表没有延迟加载段。
- tree-sitter `opt-level = "z"` 的实测体积收益只有 20,480 B（0.18%），
  不作为启动优化的主要收益；解析耗时没有明显回退。
- 源码检索未发现 HTTP/socket/遥测/崩溃上报符号；依赖的 crates.io URL
  只存在于 `Cargo.lock` 来源元数据，不是运行时请求。
- 安装器只安装英文语言页；应用界面中英混排，没有做完整本地化资源系统。

## 测量范围

- 性能数据来自共享桌面、主屏约 1280×800、系统缩放 150% 的 i5-1340P
  笔记本，安全软件和远程工具会持续占用 CPU。绝对值不能直接等同于
  1920×1080 干净基准机。
- 受控输入脚本存在固定按键间隔；它测的是端到端窗口消息到呈现，
  不替代真实用户的主观输入延迟。
- 30 分钟稳定性证据来自 M1 后台消息驱动 soak；M2/M3/M4 的冒烟覆盖了
  真实窗口操作，但没有重新跑新的 30 分钟 soak。
- M3 十种语言、亮暗主题截图使用 release，三档 DPI 使用最终 release
  的离屏 DC 捕获；两者都不是设计稿或模拟图。

## 范围外

- 插件系统、在线语法包、账号、同步。
- 遥测、崩溃上报 SDK。
- 完整无障碍树、屏幕阅读器桥和高对比度适配。
