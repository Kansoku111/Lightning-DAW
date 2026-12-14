# Lightning DAW

Rust 製の軽量な DAW です。操作は Studio One、MIDI の打ち込みは Domino を参考にしています。

A lightweight VST3/VST2 DAW for Windows, written in Rust. The UI is in Japanese.

## 主な機能

- VST3 / VST2 プラグインのホスト（Melodyne は ARA で連携）
- ASIO と Windows オーディオでの再生・録音
- ピアノロール、パターンエディタ、オートメーション、ミキサー
- WAV / MP3 / FLAC / OGG / M4A などの読み込み
- Studio One の `.song` の読み込み

## 書き出し

**File** メニューから選びます。同名ファイルがある場合は、上書きせず末尾に連番を付けます。

- **ミックスダウン**（Ctrl+E）／**ステム**（Ctrl+Shift+E）：WAV、MP3、FLAC、AAC（`.m4a`）、Ogg Vorbis（`.ogg`）、Opus（`.opus`）。複数形式を選ぶと、同じレンダーからまとめて保存します。曲全体またはループ範囲、サンプルレート、ステレオ／モノラル、残響（最大3秒）、ピーク正規化（−1 dB）を設定できます。Opus は 48 kHz、MP3 と Ogg Vorbis は 44.1 / 48 kHz で出力します。
- **MIDI**（`.mid`）：SMF Type 1（複数トラック）／Type 0（単一トラック）。トラックまたは選択したイベントを対象に、演奏されるノート、CC、ピッチベンド、テンポ、拍子（4/4）、マーカー、歌詞を保存します。ミュートしたイベントは除きます。
- **DAWproject**（`.dawproject`）：曲全体のトラック、クリップ配置、MIDI、マーカー、ミキサー設定、音量・パンのオートメーションを保存します。音声はクリップで使っていない前後の部分も含め、素材単位で格納します。プラグインや Melodyne の編集状態は含まれません。音色込みで渡す場合はステムも書き出してください。

WAV（元のサンプルレート）、MIDI、DAWproject は単体で書き出せます。それ以外の音声形式とサンプルレート変換には **FFmpeg**（libmp3lame、libvorbis、libopus、AAC、FLAC 対応）が必要です。`ffmpeg.exe` をアプリと同じフォルダに置くか、PATH を通してアプリを起動してください。

## インストールと更新（Windows x64）

初回は [GitHub Releases](https://github.com/Kansoku111/Lightning-DAW/releases) から `lightning_daw.exe` をダウンロードし、書き込み可能なフォルダに置いて起動します。更新機能がない旧版からの移行も初回のみ手動です。

起動時と起動中の約1時間ごとに GitHub の最新の正式版を確認します。新しい版の EXE が配布可能になるとアプリ内に通知します。**ダウンロード → 更新して再起動** を選んだときだけ更新します。「後で」を選んだ場合は **File → アップデートを確認…** から再度開けます。

録音中や書き出し中は更新を保留し、未保存の変更は終了前に確認します。GitHub の SHA-256 とサイズが一致した EXE だけを適用し、旧版は同じフォルダの `lightning_daw.exe.previous` に残します。

### 配信する側

1. 配信するコードを GitHub に push し、[新しいリリース](https://github.com/Kansoku111/Lightning-DAW/releases/new) を開きます。
2. そのコミットに対して、前の版より大きい `vX.Y.Z`（例：`v0.1.1`）をタグに指定し、更新内容を記入して最新の正式版として **Publish release** を押します。
3. [Release ワークフロー](https://github.com/Kansoku111/Lightning-DAW/actions/workflows/release.yml) がタグの版番号を埋め込んで Windows 用 EXE をビルドし、そのリリースに添付します。通知対象になるのは添付完了後です。通常の push、タグの作成だけ、下書き、プレリリースでは配信しません。

## ビルド

Windows 10 / 11、[Rust](https://rustup.rs/)、Visual Studio Build Tools（C++）、Vulkan 対応の GPU が必要です。

```powershell
git clone https://github.com/Kansoku111/Lightning-DAW.git
cd Lightning-DAW
cargo run --release
```

`./install.ps1` を実行すると、`%LOCALAPPDATA%\Programs\Lightning DAW` にインストールしてスタートメニューに登録します。

ソングの既定の保存先はローカルビルドではソースフォルダ内の `song-file`、配布版の新規利用では `ドキュメント\Lightning DAW\song-file` です。アプリ内更新では従来の保存先を引き継ぎます。

## テスト

```powershell
cargo test
```

実機のプラグイン、ASIO デバイス、GPU、FFmpeg が必要なテストは `#[ignore]` にしてあります。8形式の書き出しは `cargo test export_all_formats -- --ignored` で確認できます。

## ライセンス

[MIT License](LICENSE)

同梱フォント DotGothic16 は [SIL Open Font License 1.1](assets/fonts/DotGothic16-OFL.txt) です。ARA の定義（`src/vst3_host/ara_api.rs`）は Celemony Software GmbH のヘッダをもとにしており、[Apache License 2.0](licenses/ARA_API-LICENSE.txt) です。依存クレートはそれぞれのライセンスに従います（音声デコードの Symphonia は MPL-2.0）。

VST と ASIO は Steinberg Media Technologies GmbH の商標です。Studio One、Melodyne、Domino は各権利者の商標または製品名で、本プロジェクトはいずれとも関係ありません。
