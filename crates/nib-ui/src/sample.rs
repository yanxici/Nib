use nib_ui_kit::i18n::Locale;

pub fn sample_markdown(locale: Locale) -> &'static str {
    match locale {
        Locale::ZhCn => SAMPLE_ZH,
        Locale::EnUs => SAMPLE_EN,
    }
}

const SAMPLE_ZH: &str = r#"---
title: Nib 写作指南
author: Nib
---

# Nib — 极简风格的原生 Markdown 工作台

欢迎体验 **Nib**。它采用纯 Rust + GPUI 原生 GPU 渲染，结合了 **Nib 极简工作台视觉体系**（翡翠绿 / 极简黑白 / Solarized / Dracula 四套明暗主题与可选液态玻璃外壳）与 **Typora 式安静写作体验**。

> 提示：当前处于 **即时渲染模式** —— 直接点击任意标题、段落、表格或代码块即可原地编辑，按 `Esc` 立即返回排版视图。

## 核心能力一览

- [x] **即时渲染编辑（Live Preview）**：点击任意块原地编辑，纯文本始终是单一事实源
- [x] **分栏预览 / 纯阅读 / 纯源码**：标题栏一键切换，满足写作、校对、阅读与代码查看
- [x] **实时大纲（Outline）**：点击左侧活动栏的「大纲」图标即可按标题层级快速跳转
- [x] **DirectWrite 中文渲染优化**：2D 对称抗锯齿与多字重现代中文字体回退，小字号也锐利清晰
- [ ] 点击这个复选框试试看 —— 勾选会直接写回 Markdown 源文件！

## 排版与代码块演示

行内代码例如 `cargo build --profile dist` 与快捷键 `Ctrl+Shift+Z`（专注模式）都会自动套用主题强调色。

```rust
fn main() {
    let greeting = "你好，Nib！";
    println!("{greeting} — 纯 Rust 原生 GPU 渲染");
}
```

## 视图模式对照

| 模式 | 适用场景 | 特点 |
| --- | --- | --- |
| **即时（Live）** | 日常 Markdown 写作 | 所见即所得块级编辑，安静专注 |
| **分栏（Split）** | 长文排版与复杂表格 | 左源码高亮、右实时渲染对照 |
| **阅读（Read）** | 文档审阅与知识阅读 | 居中纸面、划词复制、可直接勾选待办 |
| **源码（Source）** | 代码 / 日志 / 配置 | Tree-sitter 高亮；512 KB–256 MiB 流式可编辑，>256 MiB 或超预算时 mmap 只读 |

## 常用快捷键

1. `Ctrl+N` 新建文档，`Ctrl+O` 打开文件，`Ctrl+S` 原子保存
2. `Ctrl+/` 循环切换「即时 / 分栏 / 阅读 / 源码」模式
3. `Ctrl+Shift+Z` 进入或退出 **专注模式**
4. `Ctrl+F` 文档内查找替换，`Ctrl+W` 关闭标签，`Ctrl+,` 打开设置；可在「设置 → 快捷键」中自定义全部组合键
"#;

const SAMPLE_EN: &str = r#"---
title: Nib Writing Guide
author: Nib
---

# Nib — Native Markdown Workbench in Minimal Style

Welcome to **Nib**. Built in pure Rust + GPUI, it combines **Nib's own studio-minimal aesthetic** (Emerald, Mono, Solarized, Dracula light/dark palettes + Liquid Glass shell) with a quiet, Typora-inspired Markdown writing experience.

> Tip: In **Live Preview** mode, click any heading, paragraph, table, or code block to edit inline, and press `Esc` to snap back to rendered typography.

## Highlights

- [x] **Live Block Preview**: Edit any block in place while keeping plain Markdown as the single source of truth
- [x] **Split / Read / Source Modes**: Switch seamlessly from the title bar or press `Ctrl+/`
- [x] **Live Outline**: Open the Outline drawer on the left rail to jump across headings
- [x] **Crisp CJK & Latin Typography**: DirectWrite 2D symmetric antialiasing with modern CJK fallbacks
- [ ] Click this checkbox — toggling updates the Markdown source immediately!

## Code & Inline Styling

Inline code like `cargo build --profile dist` and focus mode (`Ctrl+Shift+Z`) follow the active palette accent.

```rust
fn main() {
    let greeting = "Hello, Nib!";
    println!("{greeting} — native Rust GPUI rendering");
}
```

## View Modes

| Mode | Best For | Highlights |
| --- | --- | --- |
| **Live** | Everyday Markdown writing | Quiet block-level WYSIWYG editing |
| **Split** | Long articles & tables | Syntax-highlighted source beside live preview |
| **Read** | Clean reading & review | Centered paper, selection copy, clickable tasks |
| **Source** | Code, logs & configs | Tree-sitter highlighting; 512 KB–256 MiB streaming editor, read-only mmap above that |

## Keyboard Shortcuts

1. `Ctrl+N` new document, `Ctrl+O` open file, `Ctrl+S` atomic save
2. `Ctrl+/` cycle between Live / Split / Read / Source modes
3. `Ctrl+Shift+Z` toggle **Focus Mode**
4. `Ctrl+F` find and replace, `Ctrl+W` close tab, `Ctrl+,` open settings; customize all bindings in **Settings → Shortcuts**
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_guide_never_leaks_third_party_brand_names() {
        for locale in [Locale::ZhCn, Locale::EnUs] {
            let guide = sample_markdown(locale);
            assert!(
                !guide.to_lowercase().contains("portix"),
                "sample guide for {locale:?} must not mention third-party brand names"
            );
        }
    }
}
