# 关键词高亮

Nib 支持在任意文件上叠加自定义关键词高亮。规则按行匹配，自定义样式会覆盖 tree-sitter / UDL 生成的语法颜色，因此可以高亮注释里的 `TODO`、字符串里的占位词，或为团队内部标记设置统一颜色。

`highlight`、`warning`、`danger` 是终端式提示样式：命中的词会显示为带底色的词块，所在行会出现淡色底纹和左侧标记，状态栏同时显示当前可见区域的命中数量。其余样式只改变前景色。

## 打开规则

1. 按 `Ctrl+,` 打开设置。
2. 在「关键词高亮」一行点击「编辑」。
3. Nib 会创建并打开规则文件：
   - 便携版：`NibData\keyword-highlights.toml`
   - 安装版：`%APPDATA%\Nib\keyword-highlights.toml`
4. 保存规则文件后，回到设置页点击「重载」。

「导入」会把所选文件中的规则按名称合并到当前规则集，并重写本地规则文件；「导出」支持 Nib TOML（无损）和 Portix JSON 两种格式。设置页会显示当前规则数量和加载状态。

导入同时兼容 Portix 导出的 JSON 规则文件。Portix 的 `pattern`、`flags`、`enabled`、`foreground` 和 `background` 会转换为 Nib 规则。正则优先使用线性时间的 Rust `regex`；遇到 lookbehind、反向引用等不支持的构造时，自动回退到 `fancy-regex` 回溯引擎，并限制回溯次数。导出 Portix JSON 时，`whole_word` 会转换为 lookaround，终端式样式会映射为前景/背景色；`extensions` 和 Nib 语法样式没有 Portix 对应字段，需要无损保存时请使用 TOML。Portix 使用 JavaScript `RegExp` 语义，Rust 特有的正则写法导出后不一定能在 Portix 中解析。

## 规则格式

```toml
version = 1
enabled = true

[[rules]]
name = "TODO markers"
keywords = ["TODO", "FIXME", "HACK"]
style = "warning"
case_sensitive = true
whole_word = true
extensions = []

[[rules]]
name = "Fatal errors"
keywords = ["ERROR", "FATAL", "panic!"]
style = "danger"
case_sensitive = false
whole_word = false
extensions = []

[[rules]]
name = "Issue ids"
patterns = ["BUG-\\d+", "NIB-\\d+"]
regex = true
style = "highlight"
case_sensitive = false
whole_word = false
extensions = ["rs", "js", "ts", "tsx"]

[[rules]]
name = "Portix fatal"
patterns = ["\\[F\\]:|\\b(fatal|panic|segmentation fault)\\b"]
regex = true
style = "custom"
foreground = "#FF7070"
background = "#5A1010"
case_sensitive = false
whole_word = false
extensions = []
```

| 字段 | 说明 |
| --- | --- |
| `name` | 规则名称，导入合并时按名称替换同名规则。 |
| `keywords` | 字面量匹配项列表。 |
| `patterns` | 匹配项列表；设置 `regex = true` 时按正则表达式处理。 |
| `regex` | 默认 `false`。为 `true` 时 `patterns` / `keywords` 使用正则语法；lookbehind 和反向引用会自动回退到 `fancy-regex`。 |
| `flags` | 可选，支持 `i`（忽略大小写）、`m`（多行）、`s`（点匹配换行）。Portix 的 `g`/`u`/`v`/`y`/`d` 会被接受，但对逐行匹配没有额外作用。 |
| `style` | 终端式：`highlight`（品牌绿）、`warning`（警告黄）、`danger`（错误红）；普通前景色：`comment`、`keyword`、`string`、`number`、`type`、`function`、`property`、`constant`、`plain`；`custom` 配合下面的颜色字段。 |
| `foreground` | 可选，`#RRGGBB` 或 `#AARRGGBB`。设置后使用该前景色。 |
| `background` | 可选，`#RRGGBB` 或 `#AARRGGBB`。设置后绘制该底色的词块，并用于整行淡色提示。 |
| `case_sensitive` | 默认 `true`。 |
| `whole_word` | 默认 `true`。仅匹配完整标识符，支持中文等 Unicode 字符。 |
| `extensions` | 作用文件扩展名，不区分大小写；`[]` 表示所有文件。 |
| `enabled` | 单条规则开关，默认 `true`。 |
| 全局 `enabled` | 规则集总开关，写成 `false` 后保留规则但不应用。 |

正则按 TOML 字符串解析，反斜杠需要写成双反斜杠。例如匹配数字使用 `"\\d+"`。

## 行为与限制

- 匹配按逻辑行进行，不支持跨行正则。
- 使用 lookbehind 或反向引用时，规则会走 `fancy-regex` 回溯引擎；复杂模式仍可能较慢，单次匹配最多回溯 1,000,000 步。
- 同一行内多条规则命中时，后出现的规则优先。
- 每条规则最多 256 个匹配项，规则总数最多 512 条。
- 关键词高亮只处理可见行，不会扫描整个大文件。
- 状态栏的「高亮 N」统计当前可见行中的关键词命中次数，滚动后会随可见区域更新。
- 终端式提示与前景色样式都会跟随亮色/暗色主题切换。
