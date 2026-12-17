//! One command map shared by keyboard dispatch, UI labels, and regression tests.
use eframe::egui::{Key, Modifiers};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Command {
    Create,
    Print,
    Export,
    Save,
    SaveAs,
    Undo,
    Redo,
    Delete,
    Open,
    Home,
    PdfTools,
    Close,
    Reopen,
    MoveTab(bool),
    NextTab,
    PreviousTab,
    Find,
    FindNext,
    FindPrevious,
    SearchEnter(bool),
    GoTo,
    ZoomIn,
    ZoomOut,
    ActualSize,
    FitWidth,
    FitPage,
    ToggleFit,
    First,
    Last,
    NextPage,
    PreviousPage,
    Scroll(f32, f32),
    Screen(f32),
    Sidebar,
    Outline,
    Bookmark,
    Fullscreen,
    Back,
    Forward,
    Rotate(i8),
    SelectAll,
    Copy,
    Escape,
    Help,
    Hand,
    Text,
    CycleFocus,
}
pub(super) fn command(key: Key, m: Modifiers, typing: bool, search: bool) -> Option<Command> {
    use Command::*;
    if m.ctrl && !m.alt {
        return match key {
            Key::P if !m.shift => Some(Print),
            Key::S => Some(if m.shift { SaveAs } else { Save }),
            Key::Z if !typing => Some(if m.shift { Redo } else { Undo }),
            Key::Y if !typing => Some(Redo),
            Key::O => Some(Open),
            Key::W | Key::F4 => Some(Close),
            Key::T if m.shift => Some(Reopen),
            Key::PageUp | Key::PageDown if m.shift && !typing => {
                Some(MoveTab(key == Key::PageDown))
            }
            Key::Tab => Some(if m.shift { PreviousTab } else { NextTab }),
            Key::F => Some(Find),
            Key::G => Some(GoTo),
            Key::N if m.shift => Some(GoTo),
            Key::N => Some(Create),
            Key::Plus | Key::Equals => Some(ZoomIn),
            Key::Minus => Some(ZoomOut),
            Key::Num0 => Some(FitPage),
            Key::Num1 => Some(ActualSize),
            Key::Num2 => Some(FitWidth),
            Key::Backslash => Some(ToggleFit),
            Key::B => Some(Outline),
            Key::D if !typing && !m.shift => Some(Bookmark),
            Key::Home if !typing => Some(First),
            Key::End if !typing => Some(Last),
            Key::PageDown if !typing => Some(NextPage),
            Key::PageUp if !typing => Some(PreviousPage),
            Key::CloseBracket => Some(Rotate(1)),
            Key::OpenBracket => Some(Rotate(-1)),
            Key::A if !typing => Some(SelectAll),
            Key::C if !typing => Some(Copy),
            _ => None,
        };
    }
    if m.alt && !m.ctrl && !m.shift {
        return match key {
            Key::Home => Some(Home),
            Key::T => Some(PdfTools),
            Key::ArrowLeft => Some(Back),
            Key::ArrowRight => Some(Forward),
            _ => None,
        };
    }
    if m.alt || m.ctrl || m.command {
        return None;
    }
    match key {
        Key::F1 => Some(Help),
        Key::F3 => Some(if m.shift { FindPrevious } else { FindNext }),
        Key::F6 => Some(CycleFocus),
        Key::F9 => Some(Sidebar),
        Key::F11 => Some(Fullscreen),
        Key::Escape => Some(Escape),
        Key::Enter if search => Some(SearchEnter(m.shift)),
        _ if typing => None,
        Key::Delete => Some(Delete),
        Key::Home => Some(First),
        Key::End => Some(Last),
        Key::PageDown => Some(Screen(1.0)),
        Key::PageUp => Some(Screen(-1.0)),
        Key::ArrowDown => Some(Scroll(0.0, 40.0)),
        Key::ArrowUp => Some(Scroll(0.0, -40.0)),
        Key::ArrowRight => Some(Scroll(40.0, 0.0)),
        Key::ArrowLeft => Some(Scroll(-40.0, 0.0)),
        Key::Backspace => Some(Back),
        Key::H => Some(Hand),
        Key::V => Some(Text),
        _ => None,
    }
}
pub(super) const HELP: &[(&str, &str)] = &[
    ("Ctrl+N", "从空白页、图片或 PDF 创建文档"),
    ("Ctrl+P", "设置文件页范围并打开打印预览"),
    ("Ctrl+S / Ctrl+Shift+S", "保存 / 另存副本"),
    ("Ctrl+Z / Ctrl+Y", "撤销 / 重做文档修改；输入框优先编辑文字"),
    ("Delete", "删除所选缩略图、批注或原内容对象；输入框只删文字"),
    ("Ctrl+O", "打开文件（可多选）"),
    ("Alt+Home", "回到主页查看阅读记录"),
    ("Ctrl+Shift+方向键", "在收藏的自定义排序中移动书籍"),
    ("Alt+T", "打开 PDF 工具"),
    ("Ctrl+W / Ctrl+F4", "关闭当前标签"),
    ("Ctrl+Shift+T", "重新打开关闭的标签"),
    ("Ctrl+Shift+PageUp / PageDown", "向左 / 向右移动当前标签"),
    ("Ctrl+Tab / Ctrl+Shift+Tab", "下一个 / 上一个标签"),
    ("Ctrl+F", "当前页找书、搜笔记或文内搜索"),
    ("F3 / Shift+F3", "下一处 / 上一处搜索结果"),
    ("Enter / Shift+Enter", "搜索框中提交或定位下一处 / 上一处"),
    ("Ctrl+G / Ctrl+Shift+N", "跳转到 PDF 页码或文本进度"),
    ("Ctrl+PageDown / Ctrl+PageUp", "下一页（组）/ 上一页（组）"),
    ("PageDown / PageUp", "滚动一屏；翻页模式切换页组"),
    ("Home / End（或加 Ctrl）", "首页 / 末页"),
    ("方向键", "平移；翻页模式左右键切换页组"),
    ("Alt+← / Alt+→ / Backspace", "后退 / 前进 / 后退"),
    ("Ctrl++ / Ctrl+- / Ctrl+滚轮", "调整 PDF 缩放或正文字号"),
    ("Ctrl+0 / Ctrl+1 / Ctrl+2", "适合整页 / 实际大小 / 适合宽度"),
    ("Ctrl+\\", "切换适合整页 / 宽度"),
    ("Ctrl+[ / Ctrl+]", "逆时针 / 顺时针旋转视图（不改 PDF）"),
    ("Ctrl+A / Ctrl+C", "全选文档文字 / 复制文字"),
    ("H / V", "手形拖动 / 文字选择"),
    ("按住空格并拖动", "临时手形拖动"),
    ("Ctrl+B / F9", "目录 / 收放导航"),
    ("Ctrl+D", "添加或移除当前位置的书签"),
    ("F6", "循环聚焦工具栏、导航和正文"),
    ("F11 / Esc", "进入 / 退出沉浸全屏"),
    ("Esc", "退出临时状态；停止搜索或全文复制"),
    ("F1", "快捷键帮助"),
];
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standard_reader_shortcuts_are_bound_and_typing_is_protected() {
        assert_eq!(
            command(Key::Home, Modifiers::ALT, false, false),
            Some(Command::Home)
        );
        assert_eq!(
            command(Key::T, Modifiers::ALT, false, false),
            Some(Command::PdfTools)
        );
        for (key, expected) in [
            (Key::T, Command::Reopen),
            (Key::PageUp, Command::MoveTab(false)),
            (Key::PageDown, Command::MoveTab(true)),
        ] {
            assert_eq!(
                command(key, Modifiers::CTRL | Modifiers::SHIFT, false, false),
                Some(expected)
            );
        }
        for key in [
            Key::O,
            Key::W,
            Key::F,
            Key::G,
            Key::Plus,
            Key::Equals,
            Key::Minus,
            Key::Num0,
            Key::Num1,
            Key::Num2,
            Key::Backslash,
            Key::B,
            Key::Home,
            Key::End,
            Key::PageDown,
            Key::PageUp,
            Key::CloseBracket,
            Key::OpenBracket,
            Key::A,
            Key::C,
            Key::Tab,
        ] {
            assert!(
                command(key, Modifiers::CTRL, false, false).is_some(),
                "{key:?}"
            );
        }
        for key in [
            Key::Delete,
            Key::Home,
            Key::End,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::PageDown,
            Key::Backspace,
            Key::H,
            Key::V,
            Key::A,
        ] {
            assert_eq!(
                command(key, Modifiers::NONE, true, false),
                None,
                "typing: {key:?}"
            );
        }
        assert_eq!(command(Key::A, Modifiers::CTRL, true, false), None);
        assert_eq!(command(Key::D, Modifiers::CTRL, true, false), None);
        assert_eq!(
            command(Key::D, Modifiers::CTRL, false, false),
            Some(Command::Bookmark)
        );
        assert_eq!(command(Key::C, Modifiers::CTRL, true, false), None);
        assert_eq!(
            command(Key::Enter, Modifiers::NONE, true, true),
            Some(Command::SearchEnter(false))
        );
        assert_eq!(
            command(Key::F3, Modifiers::SHIFT, false, false),
            Some(Command::FindPrevious)
        );
        assert_eq!(
            command(Key::Tab, Modifiers::CTRL | Modifiers::SHIFT, false, false),
            Some(Command::PreviousTab)
        );
    }
}
