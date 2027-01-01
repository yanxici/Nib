use crate::{
    theme::{ICON_BTN, ICON_SM, Palette},
    ui_kit::*,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ico {
    ArrowDown,
    ArrowUp,
    Binary,
    Bold,
    BookOpen,
    Check,
    ChevronDown,
    ChevronRight,
    CircleAlert,
    CircleCheck,
    Clock3,
    Code,
    Columns2,
    Command,
    Copy,
    Download,
    ExternalLink,
    Eye,
    Feather,
    File,
    FileArchive,
    FileCode,
    FileExclamationPoint,
    FileImage,
    FilePlus,
    FileSpreadsheet,
    FileText,
    Folder,
    FolderOpen,
    FolderPlus,
    FolderTree,
    Globe,
    Heading1,
    Heading2,
    Heading3,
    Info,
    Italic,
    Keyboard,
    ListTodo,
    ListTree,
    LoaderCircle,
    Maximize2,
    Minimize2,
    Moon,
    Palette,
    PanelLeftClose,
    PanelLeftOpen,
    PenTool,
    Pencil,
    Plus,
    Quote,
    RefreshCw,
    Save,
    Scroll,
    Search,
    Settings,
    Sparkles,
    Sun,
    Table,
    Trash,
    TriangleAlert,
    X,
}

impl Ico {
    pub const ALL: &'static [Self] = &[
        Self::ArrowDown,
        Self::ArrowUp,
        Self::Binary,
        Self::Bold,
        Self::BookOpen,
        Self::Check,
        Self::ChevronDown,
        Self::ChevronRight,
        Self::CircleAlert,
        Self::CircleCheck,
        Self::Clock3,
        Self::Code,
        Self::Columns2,
        Self::Command,
        Self::Copy,
        Self::Download,
        Self::ExternalLink,
        Self::Eye,
        Self::Feather,
        Self::File,
        Self::FileArchive,
        Self::FileCode,
        Self::FileExclamationPoint,
        Self::FileImage,
        Self::FilePlus,
        Self::FileSpreadsheet,
        Self::FileText,
        Self::Folder,
        Self::FolderOpen,
        Self::FolderPlus,
        Self::FolderTree,
        Self::Globe,
        Self::Heading1,
        Self::Heading2,
        Self::Heading3,
        Self::Info,
        Self::Italic,
        Self::Keyboard,
        Self::ListTodo,
        Self::ListTree,
        Self::LoaderCircle,
        Self::Maximize2,
        Self::Minimize2,
        Self::Moon,
        Self::Palette,
        Self::PanelLeftClose,
        Self::PanelLeftOpen,
        Self::PenTool,
        Self::Pencil,
        Self::Plus,
        Self::Quote,
        Self::RefreshCw,
        Self::Save,
        Self::Scroll,
        Self::Search,
        Self::Settings,
        Self::Sparkles,
        Self::Sun,
        Self::Table,
        Self::Trash,
        Self::TriangleAlert,
        Self::X,
    ];

    pub const fn path(self) -> &'static str {
        match self {
            Self::ArrowDown => "icons/arrow-down.svg",
            Self::ArrowUp => "icons/arrow-up.svg",
            Self::Binary => "icons/binary.svg",
            Self::Bold => "icons/bold.svg",
            Self::BookOpen => "icons/book-open.svg",
            Self::Check => "icons/check.svg",
            Self::ChevronDown => "icons/chevron-down.svg",
            Self::ChevronRight => "icons/chevron-right.svg",
            Self::CircleAlert => "icons/circle-alert.svg",
            Self::CircleCheck => "icons/circle-check.svg",
            Self::Clock3 => "icons/clock-3.svg",
            Self::Code => "icons/code.svg",
            Self::Columns2 => "icons/columns-2.svg",
            Self::Command => "icons/command.svg",
            Self::Copy => "icons/copy.svg",
            Self::Download => "icons/download.svg",
            Self::ExternalLink => "icons/external-link.svg",
            Self::Eye => "icons/eye.svg",
            Self::Feather => "icons/feather.svg",
            Self::File => "icons/file.svg",
            Self::FileArchive => "icons/file-archive.svg",
            Self::FileCode => "icons/file-code.svg",
            Self::FileExclamationPoint => "icons/file-exclamation-point.svg",
            Self::FileImage => "icons/file-image.svg",
            Self::FilePlus => "icons/file-plus.svg",
            Self::FileSpreadsheet => "icons/file-spreadsheet.svg",
            Self::FileText => "icons/file-text.svg",
            Self::Folder => "icons/folder.svg",
            Self::FolderOpen => "icons/folder-open.svg",
            Self::FolderPlus => "icons/folder-plus.svg",
            Self::FolderTree => "icons/folder-tree.svg",
            Self::Globe => "icons/globe.svg",
            Self::Heading1 => "icons/heading-1.svg",
            Self::Heading2 => "icons/heading-2.svg",
            Self::Heading3 => "icons/heading-3.svg",
            Self::Info => "icons/info.svg",
            Self::Italic => "icons/italic.svg",
            Self::Keyboard => "icons/keyboard.svg",
            Self::ListTodo => "icons/list-todo.svg",
            Self::ListTree => "icons/list-tree.svg",
            Self::LoaderCircle => "icons/loader-circle.svg",
            Self::Maximize2 => "icons/maximize-2.svg",
            Self::Minimize2 => "icons/minimize-2.svg",
            Self::Moon => "icons/moon.svg",
            Self::Palette => "icons/palette.svg",
            Self::PanelLeftClose => "icons/panel-left-close.svg",
            Self::PanelLeftOpen => "icons/panel-left-open.svg",
            Self::PenTool => "icons/pen-tool.svg",
            Self::Pencil => "icons/pencil.svg",
            Self::Plus => "icons/plus.svg",
            Self::Quote => "icons/quote.svg",
            Self::RefreshCw => "icons/refresh-cw.svg",
            Self::Save => "icons/save.svg",
            Self::Scroll => "icons/scroll.svg",
            Self::Search => "icons/search.svg",
            Self::Settings => "icons/settings.svg",
            Self::Sparkles => "icons/sparkles.svg",
            Self::Sun => "icons/sun.svg",
            Self::Table => "icons/table.svg",
            Self::Trash => "icons/trash.svg",
            Self::TriangleAlert => "icons/triangle-alert.svg",
            Self::X => "icons/x.svg",
        }
    }
}

pub fn glyph(ico: Ico, size_px: f32, color: Hsla) -> Icon {
    Icon::empty()
        .path(ico.path())
        .size(px(size_px))
        .text_color(color)
}

pub fn icon_button(id: impl Into<ElementId>, ico: Ico, tip: &'static str, color: Hsla) -> Button {
    icon_button_sized(id, ico, tip, color, ICON_BTN, ICON_SM)
}

pub fn icon_button_sized(
    id: impl Into<ElementId>,
    ico: Ico,
    tip: &'static str,
    color: Hsla,
    box_px: f32,
    glyph_px: f32,
) -> Button {
    Button::new(id)
        .ghost()
        .size(px(box_px))
        .p_0()
        .child(glyph(ico, glyph_px, color))
        .accessibility_label(tip)
        .tooltip(tip)
}

#[allow(dead_code)]
pub fn ghost_action_pill(
    id: impl Into<ElementId>,
    p: Palette,
    ico: Ico,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(5.))
        .h(px(24.))
        .px(px(8.))
        .rounded(px(crate::theme::RADIUS_SM))
        .cursor_pointer()
        .text_size(px(crate::theme::TEXT_XS))
        .text_color(p.body)
        .hover(move |s| s.bg(p.hover).text_color(p.text))
        .child(glyph(ico, 13., p.muted))
        .child(label.into())
}
