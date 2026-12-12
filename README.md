# Lightning DAW

Rust 製の軽量な DAW です。操作は Studio One、MIDI の打ち込みは Domino を参考にしています。

A lightweight VST3/VST2 DAW for Windows, written in Rust. The UI is in Japanese.

## 主な機能

- VST3 / VST2 プラグインのホスト（Melodyne は ARA で連携）
- ASIO と Windows オーディオでの再生・録音
- ピアノロール、パターンエディタ、オートメーション、ミキサー
- WAV / MP3 / FLAC / OGG / M4A などの読み込みと書き出し
- Studio One の `.song` の読み込み

## ビルド

Windows 10 / 11、[Rust](https://rustup.rs/)、Visual Studio Build Tools（C++）、Vulkan 対応の GPU が必要です。

```powershell
git clone https://github.com/Kansoku111/Lightning-DAW.git
cd Lightning-DAW
cargo run --release
```

`./install.ps1` を実行すると、`%LOCALAPPDATA%\Programs\Lightning DAW` にインストールしてスタートメニューに登録します。

ソングはソースフォルダ内の `song-file` に保存されます。

## テスト

```powershell
cargo test
```

実機のプラグイン、ASIO デバイス、GPU が必要なテストは `#[ignore]` にしてあります。

## ライセンス

[MIT License](LICENSE)

同梱フォント DotGothic16 は [SIL Open Font License 1.1](assets/fonts/DotGothic16-OFL.txt) です。ARA の定義（`src/vst3_host/ara_api.rs`）は Celemony Software GmbH のヘッダをもとにしており、[Apache License 2.0](licenses/ARA_API-LICENSE.txt) です。依存クレートはそれぞれのライセンスに従います（音声デコードの Symphonia は MPL-2.0）。

VST と ASIO は Steinberg Media Technologies GmbH の商標です。Studio One、Melodyne、Domino は各権利者の商標または製品名で、本プロジェクトはいずれとも関係ありません。
