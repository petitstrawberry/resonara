# Resonara

[日本語](README.ja.md)

Resonara is a DAW written in Rust. It runs on macOS, Linux and [Scarlet](https://github.com/petitstrawberry/Scarlet), and its UI is built with [ScarletUI](https://github.com/petitstrawberry/scarlet-ui).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/arrangement-dark.webp">
  <img src="docs/images/readme/arrangement-light.webp" alt="The Resonara window with tracks and the mixer open">
</picture>

You can edit audio, mix it and export a WAV file. Recording, MIDI and instrument plug-ins are not supported yet.

## Running it

Install [Nix](https://nixos.org/download/), then run:

```sh
git clone https://github.com/petitstrawberry/resonara.git
cd resonara
./scripts/dev cargo run --locked --release -p resonara
```

Drop an audio file on the window to add it as a track. To build a package such as a macOS `.app`, see [Building and packaging](docs/building.md) (in Japanese).

## Features

- Imports WAV, MP3, FLAC, AIFF, OGG, M4A, AAC and CAF
- Split, trim, fade, reverse and normalize, without changing the original audio
- Inserts, sends, buses, side chains and plug-in delay compensation
- CLAP effects, and Audio Unit effects on macOS
- Automation of volume, pan, mute, solo, sends, bypass and plug-in parameters
- Exports 16-bit, 24-bit and 32-bit float WAV

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/automation-dark.webp">
  <img src="docs/images/readme/automation-light.webp" alt="Volume and send level automation drawn on a vocal track">
</picture>

It comes with a reverb, [Resonara Freeverb](plugins/resonara-freeverb/README.md).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/readme/freeverb-dark.webp">
  <img src="docs/images/readme/freeverb-light.webp" width="480" alt="The Resonara Freeverb editor">
</picture>

## Documentation

- [Audio graph](docs/audio-graph.md)
- [CLAP and Audio Unit host](docs/clap-host.md)
- [Scarlet port](docs/scarlet-port.md)

In Japanese:

- [User guide, with keyboard shortcuts](docs/usage.md)
- [Region editor](docs/region-editor.md)
- [Building and packaging](docs/building.md)
- [Architecture and real-time constraints](docs/architecture.md)
