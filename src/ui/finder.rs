//! The search panel: Find Command, Find Track, Find Channel, and the shortcut list
//! (all of it, or what works in one place).

use crate::model::session::{Session, TrackId};
use crate::theme::S1Colors;
use crate::ui::command::{Cmd, COMMANDS};
use egui::{Align2, CornerRadius, FontId, Key, Pos2, Sense, Vec2};

/// Where F1 was pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Arrange,
    Editor,
    Console,
    Browser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinderKind {
    Commands,
    Tracks,
    Channels,
    Shortcuts,
    Help(Place),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Command(Cmd),
    Track(TrackId),
    Channel(TrackId),
}

pub struct Finder {
    kind: FinderKind,
    query: String,
    row: usize,
    just_opened: bool,
}

impl Finder {
    pub fn new(kind: FinderKind) -> Self {
        Self {
            kind,
            query: String::new(),
            row: 0,
            just_opened: true,
        }
    }

    fn title(&self) -> &'static str {
        match self.kind {
            FinderKind::Commands => "コマンドを探す",
            FinderKind::Tracks => "トラックを探す",
            FinderKind::Channels => "チャンネルを探す",
            FinderKind::Shortcuts => "ショートカット一覧",
            FinderKind::Help(Place::Arrange) => "ヘルプ: アレンジ",
            FinderKind::Help(Place::Editor) => "ヘルプ: エディタ",
            FinderKind::Help(Place::Console) => "ヘルプ: コンソール",
            FinderKind::Help(Place::Browser) => "ヘルプ: ブラウザ",
        }
    }

    /// (name, note on the right, what picking it does)
    fn items(&self, session: &Session) -> Vec<(String, String, Pick)> {
        let channels = |timeline_only: bool| {
            session
                .tracks
                .iter()
                .enumerate()
                .filter(move |(_, t)| !timeline_only || t.has_timeline())
                .map(|(i, t)| (i + 1, t))
        };
        match self.kind {
            FinderKind::Tracks => channels(true)
                .map(|(n, t)| (t.name.clone(), n.to_string(), Pick::Track(t.id)))
                .collect(),
            FinderKind::Channels => channels(false)
                .map(|(n, t)| (t.name.clone(), n.to_string(), Pick::Channel(t.id)))
                .chain(std::iter::once((
                    session.master.name.clone(),
                    String::new(),
                    Pick::Channel(session.master.id),
                )))
                .collect(),
            kind => COMMANDS
                .iter()
                .filter(|(cmd, _, _)| match kind {
                    FinderKind::Help(place) => works_in(*cmd, place),
                    _ => true,
                })
                .map(|(cmd, name, keys)| {
                    (name.to_string(), keys.join("  "), Pick::Command(*cmd))
                })
                .collect(),
        }
    }
}

/// Which commands the help of a place lists.
fn works_in(cmd: Cmd, place: Place) -> bool {
    use Cmd::*;
    let transport = matches!(
        cmd,
        TogglePlay | Play | Stop | Record | Loop | Click | Rewind | Forward | ReturnToZero
            | Autopunch | Preroll | Precount | AllNotesOff | QwertyKeyboard
    );
    match place {
        Place::Editor => {
            transport
                || matches!(
                    cmd,
                    Editor | DetachedEditor | ZoomIn | ZoomOut | ZoomFull | ZoomInV | ZoomOutV
                        | ZoomSelection | ZoomSelectionH | ZoomLoop | UndoZoom | RedoZoom
                        | ToggleZoom | StoreZoom | Snap | Nav(..) | FocusNext | FocusPrevious
                        | Cancel | InvertSelection | Undo | Redo | Edit(_) | Grid(_)
                        | QuantizeProgram(_) | Tool(_) | Notes(_) | EventList
                )
        }
        Place::Console => {
            transport
                || matches!(
                    cmd,
                    Console | DetachedConsole | NarrowConsole | InstrumentEditor | FindChannel
                        | Mute | Solo | Monitor | GlobalMute | GlobalSolo | PreviousChannel
                        | NextChannel | RemoveTrack | UndoVisibility | RedoVisibility | Undo | Redo
                        | ChannelEditor | GroupTracks | DissolveGroup | NextBank | PreviousBank
                        | Scenes | Scene(_) | SuspendAllGroups | SuspendGroup
                        | SuspendGroupNumber(_) | NextPreset | PreviousPreset | AddTracks
                )
        }
        Place::Browser => matches!(
            cmd,
            Browser | ShowInstruments | ShowEffects | ShowPool | Search
        ),
        // Everything but what only the editor and the browser take
        Place::Arrange => !matches!(
            cmd,
            Grid(_) | Notes(_) | EventList | ShowInstruments | ShowEffects | ShowPool | Search
        ),
    }
}

/// Every word of the query is in the name or the note.
fn matches(query: &str, name: &str, note: &str) -> bool {
    let (name, note) = (name.to_lowercase(), note.to_lowercase());
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| name.contains(w) || note.contains(w))
}

/// Draws the panel while open. Returns what was picked; the panel then closes.
pub fn draw_finder(
    ctx: &egui::Context,
    finder: &mut Option<Finder>,
    session: &Session,
) -> Option<Pick> {
    let f = finder.as_mut()?;
    let items: Vec<_> = f
        .items(session)
        .into_iter()
        .filter(|(name, note, _)| matches(&f.query, name, note))
        .collect();
    let (down, up, enter, escape) = ctx.input(|i| {
        (
            i.key_pressed(Key::ArrowDown),
            i.key_pressed(Key::ArrowUp),
            i.key_pressed(Key::Enter),
            i.key_pressed(Key::Escape),
        )
    });
    // The key that opened the panel is still in this frame's input
    let opening = std::mem::take(&mut f.just_opened);
    let last = items.len().saturating_sub(1);
    if down && !opening {
        f.row = (f.row + 1).min(last);
    }
    if up && !opening {
        f.row = f.row.saturating_sub(1);
    }
    f.row = f.row.min(last);
    let mut picked = None;
    if enter && !opening {
        picked = items.get(f.row).map(|i| i.2);
    }
    let listing = matches!(f.kind, FinderKind::Shortcuts | FinderKind::Help(_));
    let screen = ctx.screen_rect();
    let height: f32 = if listing { 520.0 } else { 300.0 };
    let mut open = true;
    egui::Window::new(f.title())
        .id(egui::Id::new("finder"))
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 60.0))
        .open(&mut open)
        .show(ctx, |ui| {
            ui.set_width(420.0);
            let search = ui.add(
                egui::TextEdit::singleline(&mut f.query)
                    .hint_text("🔍")
                    .desired_width(f32::INFINITY),
            );
            if search.changed() {
                f.row = 0;
            }
            if opening || search.lost_focus() {
                search.request_focus();
            }
            egui::ScrollArea::vertical()
                .max_height(height.min(screen.height() - 160.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (i, (name, note, pick)) in items.iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 20.0),
                            Sense::click(),
                        );
                        if resp.clicked() {
                            picked = Some(*pick);
                        }
                        if i == f.row && (down || up) {
                            ui.scroll_to_rect(r, None);
                        }
                        if !ui.is_rect_visible(r) {
                            continue;
                        }
                        let p = ui.painter();
                        if i == f.row {
                            p.rect_filled(r, CornerRadius::same(2), S1Colors::BG_STRIP_SELECTED);
                        } else if resp.hovered() {
                            p.rect_filled(r, CornerRadius::same(2), S1Colors::BG_SLOT_HOVER);
                        }
                        p.text(
                            Pos2::new(r.left() + 6.0, r.center().y),
                            Align2::LEFT_CENTER,
                            name,
                            FontId::proportional(11.5),
                            S1Colors::TEXT_PRIMARY,
                        );
                        p.text(
                            Pos2::new(r.right() - 6.0, r.center().y),
                            Align2::RIGHT_CENTER,
                            note,
                            FontId::proportional(10.0),
                            S1Colors::TEXT_MUTED,
                        );
                    }
                });
        });
    if picked.is_some() || escape || !open {
        *finder = None;
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_matches_names_and_keys() {
        assert!(matches("", "保存", "Ctrl+S"));
        assert!(matches("ctrl+s", "保存", "Ctrl+S"));
        assert!(matches("ループ 先頭", "ループの先頭へ", "NumPad1"));
        assert!(!matches("ループ 終わり", "ループの先頭へ", "NumPad1"));
    }

    #[test]
    fn help_lists_what_works_in_the_place() {
        assert!(works_in(Cmd::Grid(1), Place::Editor));
        assert!(!works_in(Cmd::Grid(1), Place::Arrange));
        assert!(works_in(Cmd::ShowPool, Place::Browser));
        assert!(works_in(Cmd::FindChannel, Place::Console));
        assert!(!works_in(Cmd::NewSong, Place::Console));
    }
}
