//! The commands that have a key: one table with the name shown to the user and the
//! keys, written the way the user's Studio One key scheme (user.keyscheme) has them.
//! Keys and menus both run commands from here.

use crate::ui::keys::{Chord, KeyPress};
use crate::ui::{EditCmd, NoteOp, Tool};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavMode {
    Move,
    /// Shift
    Extend,
    /// Ctrl+Shift
    Add,
    /// Ctrl: the focus moves, the selection stays
    Focus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    // File
    NewSong,
    OpenSong,
    ImportFile,
    Save,
    Options,
    Quit,
    // View
    Editor,
    Console,
    NarrowConsole,
    Browser,
    ShowInstruments,
    ShowEffects,
    InstrumentEditor,
    ZoomIn,
    ZoomOut,
    ZoomFull,
    Snap,
    Autoscroll,
    ToggleRipple,
    Tool(Tool),
    // Range selection
    CreateRanges,
    CreateRangesOnTracks,
    SplitRange,
    ShrinkRange,
    DeleteTime,
    InsertSilence,
    FloatingWindows,
    OptionalViews,
    Fullscreen,
    ShowPool,
    Search,
    DetachedEditor,
    DetachedConsole,
    // Zoom
    ZoomLoop,
    ZoomSelection,
    ZoomSelectionH,
    ZoomInV,
    ZoomOutV,
    UndoZoom,
    RedoZoom,
    ToggleZoom,
    StoreZoom,
    // Finding and help
    FindCommand,
    FindTrack,
    FindChannel,
    Shortcuts,
    ContextHelp,
    UndoVisibility,
    RedoVisibility,
    // Transport
    TogglePlay,
    Play,
    Stop,
    Record,
    RetrospectiveRecord,
    Autopunch,
    Preroll,
    Precount,
    RecordPanel,
    AllNotesOff,
    QwertyKeyboard,
    // Export, bounce and event processing
    ExportMixdown,
    ExportStems,
    ExportMidi,
    ExportProject,
    Bounce,
    BounceToNewTrack,
    /// Event volume by 1 dB, or 0.1 dB when `fine`
    EventVolume {
        up: bool,
        fine: bool,
    },
    Normalize,
    Reverse,
    Autofades,
    EventFx,
    EditMelodyne,
    RemoveMelodyne,
    // Automation
    ShowEnvelopes,
    AutomationRead,
    AutomationTouch,
    NextParameter,
    PreviousParameter,
    TransformRange,
    ShowCurrentParameter,
    AssignParameter,
    // Mixer
    ChannelEditor,
    GroupTracks,
    DissolveGroup,
    NextBank,
    PreviousBank,
    Scenes,
    /// Scene number, counted from 1
    Scene(u8),
    SuspendAllGroups,
    /// Asks for the group
    SuspendGroup,
    /// Group number, counted from 1
    SuspendGroupNumber(u8),
    NextPreset,
    PreviousPreset,
    InsertPattern,
    CopyLoopToPad,
    InsertBendMarker,
    AlignLyrics,
    // Song
    SongSetup,
    CloseSong,
    SaveNewVersion,
    ImportSongData,
    AddTracks,
    // Takes
    NextLayer,
    PreviousLayer,
    CopyToTrack,
    Rewind,
    Forward,
    RewindBar,
    ForwardBar,
    ReturnToZero,
    Loop,
    Click,
    GotoLoopStart,
    GotoLoopEnd,
    SetLoopStart,
    SetLoopEnd,
    LocateSelection,
    LoopSelection,
    LoopSelectionSnapped,
    ReturnOnStop,
    SetPlayStart,
    PlayStartMarker,
    GotoTime,
    LocateMouse,
    PreviousHotspot,
    NextEvent,
    PreviousEvent,
    // Markers
    InsertMarker,
    InsertNamedMarker,
    StartEndToSelection,
    NextMarker,
    PreviousMarker,
    /// Asks for the marker number
    RecallMarker,
    /// Marker number, counted from 1
    Marker(u8),
    // Selection
    FocusNext,
    FocusPrevious,
    Cancel,
    SelectOnTracks,
    DeselectOnTracks,
    SelectFromStart,
    SelectToEnd,
    SelectInLoop,
    LoopFollowsSelection,
    InvertSelection,
    // Tracks and events
    Mute,
    Solo,
    Monitor,
    PreviousChannel,
    NextChannel,
    Nav(Dir, NavMode),
    RemoveTrack,
    GlobalMute,
    GlobalSolo,
    InsertPart,
    ToggleEventMute,
    // Editing
    Undo,
    Redo,
    Edit(EditCmd),
    /// Quantize grid 1/1 (1) to 1/32 (6)
    Grid(u8),
    /// Quantize settings A (1) to G (7)
    QuantizeProgram(u8),
    /// Piano roll batch edits (no keys: menus and the command search)
    Notes(NoteOp),
    /// Show / hide the piano roll's event list
    EventList,
}

/// (command, name, keys). The first key is the one menus show.
pub const COMMANDS: &[(Cmd, &str, &[&str])] = &[
    (Cmd::NewSong, "新規ソング", &["Ctrl+N"]),
    (Cmd::OpenSong, "ソングを開く", &["Ctrl+O"]),
    (Cmd::ImportFile, "オーディオファイルを読み込み", &["Ctrl+Shift+O"]),
    (Cmd::Save, "保存", &["Ctrl+S"]),
    (Cmd::Options, "オプション", &["Ctrl+,"]),
    (Cmd::SongSetup, "ソング設定", &["Ctrl+."]),
    (Cmd::CloseSong, "ソングを閉じる", &["Ctrl+W", "Ctrl+F4"]),
    (Cmd::SaveNewVersion, "別バージョンとして保存", &["Ctrl+Shift+Alt+S"]),
    (Cmd::ImportSongData, "別のソングから読み込み", &["Ctrl+Shift+I"]),
    (Cmd::AddTracks, "トラックを追加", &["T"]),
    (Cmd::InsertPattern, "パターンを作成", &["Ctrl+Shift+P"]),
    (Cmd::CopyLoopToPad, "ループ範囲をスクラッチパッドへ", &["V"]),
    (Cmd::AlignLyrics, "歌詞をカーソル位置に合わせる", &["Alt+Return"]),
    (Cmd::Quit, "終了", &["Ctrl+Q"]),
    (Cmd::Editor, "エディタ", &["F2"]),
    (Cmd::Console, "コンソール", &["F3"]),
    (Cmd::NarrowConsole, "Narrow コンソール", &["Shift+F3"]),
    (Cmd::Browser, "ブラウザ", &["F5"]),
    (Cmd::ShowInstruments, "ブラウザ: インストゥルメント", &["F6"]),
    (Cmd::ShowEffects, "ブラウザ: エフェクト", &["F7"]),
    (Cmd::InstrumentEditor, "インストゥルメントの画面", &["Shift+F11"]),
    (Cmd::ZoomIn, "拡大", &["Ctrl++", "Ctrl+NumPad+"]),
    (Cmd::ZoomOut, "縮小", &["W", "Ctrl+-", "Ctrl+NumPad-"]),
    (Cmd::ZoomFull, "全体を表示", &["Alt+Z"]),
    (Cmd::Snap, "スナップ", &["N"]),
    (Cmd::Autoscroll, "オートスクロール", &["F"]),
    (Cmd::ToggleRipple, "リップル編集", &["Ctrl+Alt+R"]),
    (Cmd::Tool(Tool::Arrow), "選択ツール", &["Q"]),
    (Cmd::Tool(Tool::Pen), "ペンツール", &["B"]),
    (Cmd::Tool(Tool::Split), "分割ツール", &["X"]),
    (Cmd::Tool(Tool::Eraser), "消しゴムツール", &["E"]),
    (Cmd::Tool(Tool::Bend), "ベンドツール", &["7"]),
    (Cmd::Tool(Tool::Listen), "リッスンツール", &["8"]),
    (Cmd::InsertBendMarker, "ベンドマーカーを置く", &["Alt+Ins"]),
    (Cmd::CreateRanges, "範囲を作成", &["Alt+R"]),
    (Cmd::CreateRangesOnTracks, "選んだトラックに範囲を作成", &["Shift+R"]),
    (Cmd::SplitRange, "範囲を分割", &["Ctrl+Alt+X"]),
    (Cmd::ShrinkRange, "範囲の終わりを前の区切りへ", &["Ctrl+Shift+Backspace"]),
    (Cmd::DeleteTime, "時間を削除", &["Ctrl+Alt+D"]),
    (Cmd::InsertSilence, "無音を挿入", &["Ctrl+Alt+I"]),
    (Cmd::FloatingWindows, "別ウィンドウを隠す / 出す", &["F12"]),
    (Cmd::OptionalViews, "周りの表示を隠す / 出す", &["Shift+F12"]),
    (Cmd::Fullscreen, "全画面表示", &["Shift+F"]),
    (Cmd::ShowPool, "ブラウザ: プール", &["F10"]),
    (Cmd::Search, "ブラウザで検索", &["Ctrl+F"]),
    (Cmd::DetachedEditor, "エディタを別ウィンドウに", &["Ctrl+F2"]),
    (Cmd::DetachedConsole, "コンソールを別ウィンドウに", &["Ctrl+F3"]),
    (Cmd::ZoomLoop, "ループを画面に合わせる", &["Shift+L"]),
    (Cmd::ZoomSelection, "選択を画面に合わせる", &["Shift+S"]),
    (Cmd::ZoomSelectionH, "選択を横幅に合わせる", &["Alt+S"]),
    (Cmd::ZoomInV, "縦に拡大", &["Shift+E", "Ctrl+Shift+NumPad+"]),
    (Cmd::ZoomOutV, "縦に縮小", &["Shift+W", "Ctrl+Shift+NumPad-"]),
    (Cmd::UndoZoom, "ズームを戻す", &["Alt+W", "Alt+Backspace"]),
    (Cmd::RedoZoom, "ズームをやり直す", &["Alt+E"]),
    (Cmd::ToggleZoom, "保存したズームと切り替え", &["Z"]),
    (Cmd::StoreZoom, "ズームを保存", &["Shift+Z"]),
    (Cmd::FindCommand, "コマンドを探す", &["Ctrl+K"]),
    (Cmd::FindTrack, "トラックを探す", &["Ctrl+Alt+T"]),
    (Cmd::FindChannel, "チャンネルを探す", &["Ctrl+Alt+C"]),
    (Cmd::Shortcuts, "ショートカット一覧", &["Alt+F1"]),
    (Cmd::ContextHelp, "この場所のヘルプ", &["F1"]),
    (Cmd::UndoVisibility, "トラックの表示を戻す", &["Ctrl+Alt+W"]),
    (Cmd::RedoVisibility, "トラックの表示をやり直す", &["Ctrl+Alt+E"]),
    (Cmd::TogglePlay, "再生 / 停止", &["Space", "Play Pause"]),
    (Cmd::Play, "再生", &["Enter"]),
    (Cmd::Stop, "停止", &["NumPad0", "Stop"]),
    // The scheme's "Record" media key has no Windows key code
    (Cmd::Record, "録音", &["R"]),
    (Cmd::RetrospectiveRecord, "さっきの演奏を取り出す", &["Shift+NumPad*"]),
    (Cmd::Autopunch, "オートパンチ", &["I"]),
    (Cmd::Preroll, "プリロール", &["O"]),
    (Cmd::Precount, "プリカウント", &["Shift+C"]),
    (Cmd::RecordPanel, "録音パネル", &["Shift+Alt+R"]),
    (Cmd::AllNotesOff, "すべての音を止める", &["#"]),
    (Cmd::QwertyKeyboard, "QWERTY キーボード", &["Caps Lock"]),
    (Cmd::ExportMixdown, "ミックスダウンを書き出し", &["Ctrl+E"]),
    (Cmd::ExportStems, "ステムを書き出し", &["Ctrl+Shift+E"]),
    (Cmd::ExportMidi, "MIDI を書き出し", &[]),
    (Cmd::ExportProject, "DAWproject を書き出し", &[]),
    (Cmd::Bounce, "バウンス", &["Ctrl+B"]),
    (Cmd::BounceToNewTrack, "新しいトラックにバウンス", &["Ctrl+Alt+B"]),
    (Cmd::EventVolume { up: true, fine: false }, "イベントの音量を上げる", &["Alt+NumPad+"]),
    (Cmd::EventVolume { up: false, fine: false }, "イベントの音量を下げる", &["Alt+NumPad-"]),
    (Cmd::EventVolume { up: true, fine: true }, "イベントの音量を少し上げる", &["Shift+Alt+NumPad+"]),
    (Cmd::EventVolume { up: false, fine: true }, "イベントの音量を少し下げる", &["Shift+Alt+NumPad-"]),
    (Cmd::Normalize, "ノーマライズ", &["Alt+N"]),
    (Cmd::Reverse, "リバース", &["Ctrl+R"]),
    (Cmd::Autofades, "自動フェード", &["Shift+X"]),
    (Cmd::EventFx, "Event FX", &["Alt+F"]),
    (Cmd::EditMelodyne, "Melodyne で編集", &["Ctrl+M"]),
    (Cmd::RemoveMelodyne, "Melodyne を削除", &["Ctrl+Alt+M"]),
    (Cmd::ShowEnvelopes, "オートメーションを表示", &["A"]),
    (Cmd::AutomationRead, "オートメーション Read", &["J"]),
    (Cmd::AutomationTouch, "オートメーション Touch", &["K"]),
    (Cmd::NextParameter, "次のパラメーター", &["H"]),
    (Cmd::PreviousParameter, "前のパラメーター", &["Shift+H"]),
    (Cmd::TransformRange, "範囲を変形", &["Alt+T"]),
    (Cmd::ShowCurrentParameter, "操作中のパラメーターを表示", &["Alt+A"]),
    (Cmd::AssignParameter, "操作中のパラメーターを MIDI に割り当て", &["Alt+M"]),
    (Cmd::ChannelEditor, "チャンネルエディター", &["F11"]),
    (Cmd::GroupTracks, "選んだトラックをグループにする", &["Ctrl+G"]),
    (Cmd::DissolveGroup, "グループを解散", &["Ctrl+Shift+G"]),
    (Cmd::NextBank, "コンソールの次のページ", &["}"]),
    (Cmd::PreviousBank, "コンソールの前のページ", &["{"]),
    (Cmd::Scenes, "ミキサーシーン", &["Ctrl+Alt+S"]),
    (Cmd::Scene(1), "シーン1を呼び出す", &["Ctrl+NumPad1"]),
    (Cmd::Scene(2), "シーン2を呼び出す", &["Ctrl+NumPad2"]),
    (Cmd::Scene(3), "シーン3を呼び出す", &["Ctrl+NumPad3"]),
    (Cmd::Scene(4), "シーン4を呼び出す", &["Ctrl+NumPad4"]),
    (Cmd::Scene(5), "シーン5を呼び出す", &["Ctrl+NumPad5"]),
    (Cmd::Scene(6), "シーン6を呼び出す", &["Ctrl+NumPad6"]),
    (Cmd::Scene(7), "シーン7を呼び出す", &["Ctrl+NumPad7"]),
    (Cmd::Scene(8), "シーン8を呼び出す", &["Ctrl+NumPad8"]),
    (Cmd::Scene(9), "シーン9を呼び出す", &["Ctrl+NumPad9"]),
    (Cmd::Scene(10), "シーン10を呼び出す", &["Ctrl+NumPad0"]),
    (Cmd::SuspendAllGroups, "全グループを一時解除", &["Ctrl+Alt+G"]),
    (Cmd::SuspendGroup, "グループを一時解除", &["Shift+G"]),
    (Cmd::SuspendGroupNumber(1), "グループ1を一時解除", &["Alt+1"]),
    (Cmd::SuspendGroupNumber(2), "グループ2を一時解除", &["Alt+2"]),
    (Cmd::SuspendGroupNumber(3), "グループ3を一時解除", &["Alt+3"]),
    (Cmd::SuspendGroupNumber(4), "グループ4を一時解除", &["Alt+4"]),
    (Cmd::SuspendGroupNumber(5), "グループ5を一時解除", &["Alt+5"]),
    (Cmd::SuspendGroupNumber(6), "グループ6を一時解除", &["Alt+6"]),
    (Cmd::SuspendGroupNumber(7), "グループ7を一時解除", &["Alt+7"]),
    (Cmd::SuspendGroupNumber(8), "グループ8を一時解除", &["Alt+8"]),
    (Cmd::SuspendGroupNumber(9), "グループ9を一時解除", &["Alt+9"]),
    (Cmd::SuspendGroupNumber(10), "グループ10を一時解除", &["Alt+0"]),
    (Cmd::NextPreset, "次のプリセット", &["Alt+Page Down"]),
    (Cmd::PreviousPreset, "前のプリセット", &["Alt+Page Up"]),
    (Cmd::NextLayer, "次のテイクに差し替え", &["Alt+H"]),
    (Cmd::PreviousLayer, "前のテイクに差し替え", &["Alt+G"]),
    (Cmd::CopyToTrack, "テイクの範囲をトラックへ", &["Alt+V"]),
    (Cmd::Rewind, "巻き戻し", &["NumPad-", "Rewind"]),
    (Cmd::Forward, "早送り", &["NumPad+", "Forward"]),
    (Cmd::RewindBar, "1小節戻る", &["Shift+NumPad-", "Shift+Rewind"]),
    (Cmd::ForwardBar, "1小節進む", &["Shift+NumPad+", "Shift+Forward"]),
    (Cmd::ReturnToZero, "ゼロへ戻る", &["NumPad.", ","]),
    (Cmd::Loop, "ループ", &["/", "NumPad/"]),
    (Cmd::Click, "メトロノーム", &["C"]),
    (Cmd::GotoLoopStart, "ループの先頭へ", &["NumPad1"]),
    (Cmd::GotoLoopEnd, "ループの終わりへ", &["NumPad2"]),
    (Cmd::SetLoopStart, "ループの先頭を今の位置に", &["Alt+NumPad1"]),
    (Cmd::SetLoopEnd, "ループの終わりを今の位置に", &["Alt+NumPad2"]),
    (Cmd::LocateSelection, "選択の先頭へ", &["L"]),
    (Cmd::LoopSelectionSnapped, "選択をループに", &["P"]),
    (Cmd::LoopSelection, "選択をループに（スナップなし）", &["Shift+P"]),
    (Cmd::ReturnOnStop, "停止で再生開始位置に戻る", &["Alt+NumPad0"]),
    (Cmd::SetPlayStart, "再生開始マーカーを置く", &["Alt+O"]),
    (Cmd::PlayStartMarker, "再生開始マーカーを使う", &["Alt+P"]),
    (Cmd::GotoTime, "時間を指定して移動", &["Ctrl+T"]),
    (Cmd::LocateMouse, "マウスの位置へ移動", &["Ctrl+Space"]),
    (Cmd::PreviousHotspot, "前の区切りへ", &["Ctrl+Backspace"]),
    (Cmd::NextEvent, "次のイベントの頭へ", &["Shift+Alt+N"]),
    (Cmd::PreviousEvent, "前のイベントの頭へ", &["Shift+Alt+B"]),
    (Cmd::InsertMarker, "マーカーを置く", &["Y", "Ins"]),
    (Cmd::InsertNamedMarker, "名前を付けてマーカーを置く", &["Shift+Y", "Shift+Ins"]),
    (Cmd::StartEndToSelection, "曲の開始・終了を選択に合わせる", &["Alt+Y"]),
    (Cmd::NextMarker, "次のマーカーへ", &["Shift+N"]),
    (Cmd::PreviousMarker, "前のマーカーへ", &["Shift+B"]),
    (Cmd::RecallMarker, "番号を指定してマーカーへ", &["Ctrl+NumPad."]),
    (Cmd::Marker(1), "マーカー1へ", &["NumPad3"]),
    (Cmd::Marker(2), "マーカー2へ", &["NumPad4"]),
    (Cmd::Marker(3), "マーカー3へ", &["NumPad5"]),
    (Cmd::Marker(4), "マーカー4へ", &["NumPad6"]),
    (Cmd::Marker(5), "マーカー5へ", &["NumPad7"]),
    (Cmd::Marker(6), "マーカー6へ", &["NumPad8"]),
    (Cmd::Marker(7), "マーカー7へ", &["NumPad9"]),
    (Cmd::Mute, "トラックをミュート", &["M"]),
    (Cmd::Solo, "トラックをソロ", &["S"]),
    (Cmd::Monitor, "モニター", &["U"]),
    (Cmd::PreviousChannel, "前のチャンネル", &["["]),
    (Cmd::NextChannel, "次のチャンネル", &["]"]),
    (Cmd::Nav(Dir::Left, NavMode::Move), "左へ", &["Left Arrow"]),
    (Cmd::Nav(Dir::Left, NavMode::Extend), "左へ選択を広げる", &["Shift+Left Arrow"]),
    (Cmd::Nav(Dir::Left, NavMode::Add), "左を選択に足す", &["Ctrl+Shift+Left Arrow"]),
    (Cmd::Nav(Dir::Left, NavMode::Focus), "左へフォーカス", &["Ctrl+Left Arrow"]),
    (Cmd::Nav(Dir::Right, NavMode::Move), "右へ", &["Right Arrow"]),
    (Cmd::Nav(Dir::Right, NavMode::Extend), "右へ選択を広げる", &["Shift+Right Arrow"]),
    (Cmd::Nav(Dir::Right, NavMode::Add), "右を選択に足す", &["Ctrl+Shift+Right Arrow"]),
    (Cmd::Nav(Dir::Right, NavMode::Focus), "右へフォーカス", &["Ctrl+Right Arrow"]),
    (Cmd::Nav(Dir::Up, NavMode::Move), "上へ", &["Up Arrow"]),
    (Cmd::Nav(Dir::Up, NavMode::Extend), "上へ選択を広げる", &["Shift+Up Arrow"]),
    (Cmd::Nav(Dir::Up, NavMode::Add), "上を選択に足す", &["Ctrl+Shift+Up Arrow"]),
    (Cmd::Nav(Dir::Up, NavMode::Focus), "上へフォーカス", &["Ctrl+Up Arrow"]),
    (Cmd::Nav(Dir::Down, NavMode::Move), "下へ", &["Down Arrow"]),
    (Cmd::Nav(Dir::Down, NavMode::Extend), "下へ選択を広げる", &["Shift+Down Arrow"]),
    (Cmd::Nav(Dir::Down, NavMode::Add), "下を選択に足す", &["Ctrl+Shift+Down Arrow"]),
    (Cmd::Nav(Dir::Down, NavMode::Focus), "下へフォーカス", &["Ctrl+Down Arrow"]),
    (Cmd::Nav(Dir::Home, NavMode::Move), "曲の先頭へ", &["Home"]),
    (Cmd::Nav(Dir::Home, NavMode::Extend), "先頭まで選択を広げる", &["Shift+Home"]),
    (Cmd::Nav(Dir::Home, NavMode::Add), "先頭まで選択に足す", &["Ctrl+Shift+Home"]),
    (Cmd::Nav(Dir::Home, NavMode::Focus), "先頭までフォーカス", &["Ctrl+Home"]),
    (Cmd::Nav(Dir::End, NavMode::Move), "曲の最後へ", &["End"]),
    (Cmd::Nav(Dir::End, NavMode::Extend), "最後まで選択を広げる", &["Shift+End"]),
    (Cmd::Nav(Dir::End, NavMode::Add), "最後まで選択に足す", &["Ctrl+Shift+End"]),
    (Cmd::Nav(Dir::End, NavMode::Focus), "最後までフォーカス", &["Ctrl+End"]),
    (Cmd::Nav(Dir::PageUp, NavMode::Move), "1画面戻る", &["Page Up"]),
    (Cmd::Nav(Dir::PageUp, NavMode::Extend), "1画面前まで選択を広げる", &["Shift+Page Up"]),
    (Cmd::Nav(Dir::PageUp, NavMode::Add), "1画面前まで選択に足す", &["Ctrl+Shift+Page Up"]),
    (Cmd::Nav(Dir::PageUp, NavMode::Focus), "1画面前までフォーカス", &["Ctrl+Page Up"]),
    (Cmd::Nav(Dir::PageDown, NavMode::Move), "1画面進む", &["Page Down"]),
    (Cmd::Nav(Dir::PageDown, NavMode::Extend), "1画面先まで選択を広げる", &["Shift+Page Down"]),
    (Cmd::Nav(Dir::PageDown, NavMode::Add), "1画面先まで選択に足す", &["Ctrl+Shift+Page Down"]),
    (Cmd::Nav(Dir::PageDown, NavMode::Focus), "1画面先までフォーカス", &["Ctrl+Page Down"]),
    (Cmd::FocusNext, "次の項目", &["Tab"]),
    (Cmd::FocusPrevious, "前の項目", &["Shift+Tab"]),
    (Cmd::Cancel, "中断・閉じる", &["Esc"]),
    (Cmd::SelectOnTracks, "選んだトラックのイベントを選択", &["Ctrl+Shift+A"]),
    (Cmd::DeselectOnTracks, "選んだトラックのイベントの選択を解除", &["Ctrl+Shift+D"]),
    (Cmd::SelectFromStart, "先頭からイベントまで選択", &["Shift+Alt+Home"]),
    (Cmd::SelectToEnd, "イベントから最後まで選択", &["Shift+Alt+End"]),
    (Cmd::SelectInLoop, "ループ内を選択", &["Alt+L"]),
    (Cmd::LoopFollowsSelection, "ループ範囲を選択に合わせる", &["Ctrl+Alt+P"]),
    (Cmd::InvertSelection, "選択を反転", &["Ctrl+I"]),
    (Cmd::RemoveTrack, "トラックを削除", &["Shift+T"]),
    (Cmd::GlobalMute, "ミュートを全部解除", &["Ctrl+Shift+M"]),
    (Cmd::GlobalSolo, "ソロを全部解除", &["Ctrl+Shift+S"]),
    (Cmd::InsertPart, "インストゥルメントパートを作成", &["Ctrl+P"]),
    (Cmd::ToggleEventMute, "イベントをミュート", &["Shift+M"]),
    (Cmd::Undo, "元に戻す", &["Ctrl+Z"]),
    (Cmd::Redo, "やり直す", &["Ctrl+Shift+Z"]),
    (Cmd::Edit(EditCmd::Cut), "切り取り", &["Ctrl+X"]),
    (Cmd::Edit(EditCmd::Copy), "コピー", &["Ctrl+C"]),
    (Cmd::Edit(EditCmd::Paste), "貼り付け", &["Ctrl+V"]),
    (Cmd::Edit(EditCmd::Duplicate), "複製", &["D"]),
    (Cmd::Edit(EditCmd::DuplicateShared), "共有複製", &["Shift+D"]),
    (Cmd::Edit(EditCmd::Split), "カーソル位置で分割", &["Alt+X"]),
    (Cmd::Edit(EditCmd::MoveToCursor), "カーソル位置へ移動", &["Ctrl+L"]),
    (Cmd::Edit(EditCmd::Delete), "削除", &["Del", "Backspace"]),
    (Cmd::Edit(EditCmd::SelectAll), "すべて選択", &["Ctrl+A"]),
    (Cmd::Edit(EditCmd::DeselectAll), "選択を解除", &["Ctrl+D"]),
    (Cmd::Edit(EditCmd::Nudge { forward: false, bar: false }), "左へずらす", &["Alt+Left Arrow"]),
    (Cmd::Edit(EditCmd::Nudge { forward: true, bar: false }), "右へずらす", &["Alt+Right Arrow"]),
    (Cmd::Edit(EditCmd::Nudge { forward: false, bar: true }), "1小節左へ", &["Ctrl+Alt+Left Arrow"]),
    (Cmd::Edit(EditCmd::Nudge { forward: true, bar: true }), "1小節右へ", &["Ctrl+Alt+Right Arrow"]),
    (Cmd::Edit(EditCmd::NudgeVertical { up: true }), "上へずらす", &["Alt+Up Arrow"]),
    (Cmd::Edit(EditCmd::NudgeVertical { up: false }), "下へずらす", &["Alt+Down Arrow"]),
    (Cmd::Edit(EditCmd::QuantizeHalf), "クオンタイズ 50%", &["Alt+Q"]),
    (Cmd::Edit(EditCmd::RestoreTiming), "タイミングを戻す", &["Shift+Q"]),
    (Cmd::Edit(EditCmd::NudgeFine { up: true }), "細かく上へ", &["Shift+Alt+Up Arrow"]),
    (Cmd::Edit(EditCmd::NudgeFine { up: false }), "細かく下へ", &["Shift+Alt+Down Arrow"]),
    (Cmd::Edit(EditCmd::SplitLoop), "ループの両端で分割", &["Ctrl+Shift+X"]),
    (Cmd::Edit(EditCmd::DuplicateInsert), "複製して挿入", &["Alt+D"]),
    (Cmd::Edit(EditCmd::PasteOriginal), "元の位置に貼り付け", &["Ctrl+Shift+V"]),
    (Cmd::Edit(EditCmd::Merge), "結合", &["G"]),
    (Cmd::Edit(EditCmd::SeparateShared), "共有を解除", &["Alt+C"]),
    (Cmd::EventList, "イベントリスト", &[]),
    (Cmd::Notes(NoteOp::Batch), NoteOp::Batch.name(), &[]),
    (Cmd::Notes(NoteOp::Compress), NoteOp::Compress.name(), &[]),
    (Cmd::Notes(NoteOp::StrumUp), NoteOp::StrumUp.name(), &[]),
    (Cmd::Notes(NoteOp::StrumDown), NoteOp::StrumDown.name(), &[]),
    (Cmd::Notes(NoteOp::Humanize), NoteOp::Humanize.name(), &[]),
    (Cmd::Notes(NoteOp::FixOverlaps), NoteOp::FixOverlaps.name(), &[]),
    (Cmd::Notes(NoteOp::Reverse), NoteOp::Reverse.name(), &[]),
    (Cmd::Notes(NoteOp::Swing), NoteOp::Swing.name(), &[]),
    (Cmd::Notes(NoteOp::ChordTop), NoteOp::ChordTop.name(), &[]),
    (Cmd::Notes(NoteOp::ChordBottom), NoteOp::ChordBottom.name(), &[]),
    (Cmd::Notes(NoteOp::OnBeat), NoteOp::OnBeat.name(), &[]),
    (Cmd::Notes(NoteOp::OffBeat), NoteOp::OffBeat.name(), &[]),
    (Cmd::Notes(NoteOp::LengthRange), NoteOp::LengthRange.name(), &[]),
    (Cmd::QuantizeProgram(1), "クオンタイズ設定 A", &["Ctrl+Alt+1"]),
    (Cmd::QuantizeProgram(2), "クオンタイズ設定 B", &["Ctrl+Alt+2"]),
    (Cmd::QuantizeProgram(3), "クオンタイズ設定 C", &["Ctrl+Alt+3"]),
    (Cmd::QuantizeProgram(4), "クオンタイズ設定 D", &["Ctrl+Alt+4"]),
    (Cmd::QuantizeProgram(5), "クオンタイズ設定 E", &["Ctrl+Alt+5"]),
    (Cmd::QuantizeProgram(6), "クオンタイズ設定 F", &["Ctrl+Alt+6"]),
    (Cmd::QuantizeProgram(7), "クオンタイズ設定 G", &["Ctrl+Alt+7"]),
    (Cmd::Grid(1), "グリッド 1/1", &["1"]),
    (Cmd::Grid(2), "グリッド 1/2", &["2"]),
    (Cmd::Grid(3), "グリッド 1/4", &["3"]),
    (Cmd::Grid(4), "グリッド 1/8", &["4"]),
    (Cmd::Grid(5), "グリッド 1/16", &["5"]),
    (Cmd::Grid(6), "グリッド 1/32", &["6"]),
];

/// The command the pressed key is bound to.
pub fn lookup(press: &KeyPress) -> Option<Cmd> {
    COMMANDS.iter().find_map(|(cmd, _, keys)| {
        keys.iter()
            .any(|k| Chord::parse(k).is_some_and(|c| c.matches(press)))
            .then_some(*cmd)
    })
}

/// The key shown for a command ("" when it has none).
pub fn key_of(cmd: Cmd) -> &'static str {
    COMMANDS
        .iter()
        .find(|(c, _, _)| *c == cmd)
        .and_then(|(_, _, keys)| keys.first().copied())
        .unwrap_or("")
}

/// Menu text: the label and its key.
pub fn label(text: &str, cmd: Cmd) -> String {
    match key_of(cmd) {
        "" => text.to_string(),
        key => format!("{}    {}", text, key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_parses_and_is_bound_once() {
        let mut seen: Vec<(Chord, &str)> = Vec::new();
        for (cmd, name, keys) in COMMANDS {
            for k in *keys {
                let chord = Chord::parse(k).unwrap_or_else(|| panic!("{name}: bad key {k}"));
                if let Some((_, other)) = seen.iter().find(|(c, _)| *c == chord) {
                    panic!("{k} is bound to {other} and {name}");
                }
                seen.push((chord, name));
            }
            assert_eq!(COMMANDS.iter().filter(|(c, _, _)| c == cmd).count(), 1, "{name}");
        }
    }

    #[test]
    fn select_pen_and_split_tools_have_their_own_keys() {
        for (key, tool) in [("Q", Tool::Arrow), ("B", Tool::Pen), ("X", Tool::Split)] {
            let owners: Vec<Cmd> = COMMANDS
                .iter()
                .filter(|(_, _, keys)| keys.contains(&key))
                .map(|(cmd, _, _)| *cmd)
                .collect();
            assert_eq!(owners, vec![Cmd::Tool(tool)], "{key}");
            assert_eq!(key_of(Cmd::Tool(tool)), key);
        }
    }

    /// Compares the table with the user's own key scheme (only on their PC):
    /// `cargo test key_scheme -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn key_scheme_is_covered() {
        // Studio One pages, and commands without a known meaning here
        const NOT_FOR_US: [&str; 7] = [
            "Ctrl+Tab",
            "Ctrl+Shift+Tab",
            "Alt+Home",
            "Ctrl+Enter",
            "9",
            "0",
            "Ctrl+Shift+Alt+F12",
        ];
        let path = std::path::PathBuf::from(std::env::var_os("APPDATA").expect("APPDATA"))
            .join("PreSonus/Studio One 6/user.keyscheme");
        let text = std::fs::read_to_string(path).expect("user.keyscheme");
        let bound: Vec<Chord> = COMMANDS
            .iter()
            .flat_map(|(_, _, keys)| keys.iter().filter_map(|k| Chord::parse(k)))
            .collect();
        let (mut total, mut works) = (0, 0);
        let mut missing = Vec::new();
        for block in text.split("<Command ").skip(1) {
            let keys: Vec<String> = block
                .split("<Key name=\"")
                .skip(1)
                .filter_map(|k| k.split('"').next())
                .map(|k| k.replace("&amp;", "&"))
                .collect();
            if keys.is_empty() {
                continue;
            }
            total += 1;
            let mut all = true;
            for k in keys {
                // The "Record" media key cannot be received
                if k == "Record" {
                    continue;
                }
                if !Chord::parse(&k).is_some_and(|c| bound.contains(&c)) {
                    all = false;
                    if !NOT_FOR_US.contains(&k.as_str()) {
                        missing.push(k);
                    }
                }
            }
            works += all as usize;
        }
        println!("commands with a key: {total}, working: {works}");
        assert!(missing.is_empty(), "not bound ({}): {:?}", missing.len(), missing);
    }
}
