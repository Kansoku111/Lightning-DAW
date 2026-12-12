//! A small window that asks for one line of text (marker names, positions).

use egui::{Align2, Context, Key, TextEdit};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PromptKind {
    /// A named marker at this position
    NewMarker(f64),
    RenameMarker(u32),
    RecallMarker,
    GotoTime,
    /// "start end" of the time to remove / to insert, without a range selection
    DeleteTime,
    InsertSilence,
    /// A group number, or the start of its name
    SuspendGroup,
    RenameGroup(u32),
    RenameScene(usize),
    /// Name of the copy Save New Version writes
    NewVersion,
    RenamePad(u32),
    NewLyric(f64),
    EditLyric(u32),
}

pub struct Prompt {
    kind: PromptKind,
    text: String,
    /// Not shown yet: take the keyboard and select the text
    fresh: bool,
}

impl Prompt {
    pub fn new(kind: PromptKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
            fresh: true,
        }
    }
}

/// Draws the open prompt. Returns the answer once Enter or OK is pressed.
pub fn draw_prompt(ctx: &Context, prompt: &mut Option<Prompt>) -> Option<(PromptKind, String)> {
    let p = prompt.as_mut()?;
    let title = match p.kind {
        PromptKind::NewMarker(_) => "マーカー名",
        PromptKind::RenameMarker(_) => "マーカー名",
        PromptKind::RecallMarker => "マーカー番号",
        PromptKind::GotoTime => "移動先（小節.拍 / 分:秒）",
        PromptKind::DeleteTime => "時間を削除（開始 終了）",
        PromptKind::InsertSilence => "無音を挿入（開始 終了）",
        PromptKind::SuspendGroup => "グループ番号 / 名前",
        PromptKind::RenameGroup(_) => "グループ名",
        PromptKind::RenameScene(_) => "シーン名",
        PromptKind::NewVersion => "バージョン名",
        PromptKind::RenamePad(_) => "スクラッチパッド名",
        PromptKind::NewLyric(_) | PromptKind::EditLyric(_) => "歌詞",
    };
    let mut open = true;
    let mut done = false;
    egui::Window::new(title)
        .id(egui::Id::new("prompt"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, [0.0, -60.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let te = ui.add(TextEdit::singleline(&mut p.text).desired_width(200.0));
                if p.fresh {
                    p.fresh = false;
                    te.request_focus();
                    select_all(ctx, te.id, p.text.chars().count());
                }
                let entered = te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                done = ui.button("OK").clicked() || entered;
            });
        });
    if done {
        return prompt.take().map(|p| (p.kind, p.text));
    }
    if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
        *prompt = None;
    }
    None
}

pub(super) fn select_all(ctx: &Context, id: egui::Id, len: usize) {
    use egui::text::{CCursor, CCursorRange};
    let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(len))));
    state.store(ctx, id);
}
