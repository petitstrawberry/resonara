# Resonara

[English](README.md)

Rustで書いているDAWです。macOS、Linux、[Scarlet](https://github.com/petitstrawberry/Scarlet)で動きます。UIは[ScarletUI](https://github.com/petitstrawberry/scarlet-ui)製です。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/arrangement-dark.webp">
  <img src="docs/images/readme/arrangement-light.webp" alt="トラックとミキサーを開いたResonaraのウィンドウ">
</picture>

オーディオの編集、ミックス、WAVの書き出しができます。録音、MIDI、音源プラグインは未対応です。

## 起動

[Nix](https://nixos.org/download/)を入れて、次を実行します。

```sh
git clone https://github.com/petitstrawberry/resonara.git
cd resonara
./scripts/dev cargo run --locked --release -p resonara
```

ウィンドウにオーディオファイルをドロップするとトラックになります。`.app` などのパッケージの作り方は[ビルドとパッケージ](docs/building.md)にあります。

## 機能

- WAV、MP3、FLAC、AIFF、OGG、M4A、AAC、CAFの読み込み
- 分割、トリム、フェード、反転、ノーマライズ（元のデータは変更しない）
- インサート、センド、バス、サイドチェイン、プラグインの遅延補正
- CLAPエフェクト。macOSではAudio Unitエフェクトも
- 音量、パン、ミュート、ソロ、センド、バイパス、プラグインのパラメータのオートメーション
- 16bit、24bit、32bit floatのWAV書き出し

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/automation-dark.webp">
  <img src="docs/images/readme/automation-light.webp" alt="ボーカルのトラックに音量とセンド量のオートメーションを描いたところ">
</picture>

リバーブの[Resonara Freeverb](plugins/resonara-freeverb/README.md)が付属しています。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/freeverb-dark.webp">
  <img src="docs/images/readme/freeverb-light.webp" width="480" alt="Resonara Freeverbの画面">
</picture>

## ドキュメント

- [操作ガイド](docs/usage.md)（ショートカットもここ）
- [波形エディタ](docs/region-editor.md)
- [ビルドとパッケージ](docs/building.md)
- [構成とリアルタイム制約](docs/architecture.md)
- [音声グラフ](docs/audio-graph.md)
- [CLAPとAudio Unitのホスト](docs/clap-host.md)
- [Scarletへの移植](docs/scarlet-port.md)
