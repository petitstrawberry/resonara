# ビルドとパッケージ

## ソースから起動する

Nixをインストールした環境で、次を実行します。依存するScarletUIはCargoがGitから取得するため、隣接チェックアウトは不要です。

```sh
git clone https://github.com/petitstrawberry/resonara.git
cd resonara
./scripts/dev cargo run --locked --release -p resonara
```

ScarletUIはGit revision `042f300d04454330155f63d6dfc3c94d8e7c0a97` に固定しています。SGFXもScarletUIが指定する固定Git revisionを使い、推移的依存の正確な解決結果を`Cargo.lock`に記録しています。SWS protocol はScarletUIが要求するScarlet runtimeの固定Git revisionを使います。隣接 checkout の変更は不要です。

```sh
# 空の新規プロジェクト（Master 0 dB）
./scripts/dev cargo run --locked --release -p resonara
# 保存済みプロジェクト
./scripts/dev cargo run --locked -p resonara -- --project session.resonara.json
```

`scripts/dev` はPATH上の `nix` を使います。別のNix実行ファイルやnix-portable用ラッパーを使う場合は `RESONARA_NIX=/path/to/nix-wrapper ./scripts/dev ...` を指定できます。ラッパーは通常の`nix`と同じ引数を受け取ってください。Cargoのキャッシュ・出力先は `CARGO_HOME`・`CARGO_TARGET_DIR` で任意に設定できます。`nix develop` でも開発できます。flakeはboxcraftと共有開発環境を参考に、Scarlet RustとNixpkgsを固定しています。LinuxではALSA、Vulkan/Mesa、X11/Wayland、フォントを用意し、CPALがALSAを使います。macOSではCPALがCoreAudio、ScarletUI/SGFXがネイティブウィンドウとGPUを使います。

ScarletUI自体を編集する場合に限り、未コミットのCargo `[patch]` 設定でローカルチェックアウトへ切り替えられます。通常のビルド・検証は上記のGit依存と`--locked`を使い、マシン固有のpath指定をコミットしないでください。

## パッケージ

macOSの `.app` とLinuxのインストール用ツリーは [Appcoat](https://github.com/petitstrawberry/appcoat) で作成します。アプリID・名前・バージョン・アイコン・同梱リソースは `appcoat.toml` に記述しています。バージョンは `crates/resonara-app/Cargo.toml` と一致させてください。一致しない場合はビルドが失敗します。

```sh
./scripts/dev python3 scripts/package.py
```

releaseビルドを行い、実行ファイルの隣に生成された同梱Freeverb（`plugins/`）を `build/appcoat/plugins` へ集めてからAppcoatで包みます。出力先はmacOSでは `dist/macos/Resonara.app`、Linuxでは `dist/linux/resonara` です。既存の出力は上書きしないため、作り直すときは削除するか `--output` で別の場所を指定してください。`--artifact /path/to/resonara` ではビルド済みの実行ファイル（隣に `plugins/` があるもの）を包みます。開発シェルにはflakeと同じrevisionのAppcoatが入っています。

パッケージ内ではFreeverbを `plugins` リソースとして置き、macOSでは `Resonara.app/Contents/Resources/plugins/`、Linuxでは `share/appcoat/org.scarlet-os.resonara/resources/plugins/` から読み込みます。ライセンス文書は同じリソース内の `licenses/` に入ります。macOSのアプリはad-hoc署名のみで、配布用の署名・公証は行いません。

Nixからは同じ構成のパッケージをビルドできます。

```sh
nix build
```

macOSでは `result/Applications/Resonara.app`、Linuxでは `result/bin/resonara` を起動します。Linuxの `bin/resonara` はNixのランタイムライブラリとフォント設定を渡すラッパーです。プロジェクトは `--project <path>` で開くため、デスクトップエントリーはファイルを開く指定を持ちません。

## 検証

```sh
./scripts/dev bash scripts/verify
./scripts/dev bash scripts/headless bash scripts/gui-smoke
```

`verify` はGit依存の固定・同一性、フォーマット、workspaceテスト、ビルドを実行します。LinuxではさらにALSAファイル出力の音声スモークを実行します。スモーク用ALSA設定はそのプロセス内だけに適用し、システム設定は変更しません。実デバイスを使わず、CPALのコールバック進行と非ゼロの音声出力を検査します。macOSではALSAスモークを明示的にスキップし、通常起動時のCoreAudio再生を別に確認します。`headless`と`gui-smoke`はLinux専用で、Macではネイティブウィンドウを使います。GUIスモークは毎回新しい出力フォルダーを作り、過去の保存・書出し結果で誤って成功しないようにしています。`RESONARA_BIN`でGUI検証用の実行ファイルを変更できます。

`artifacts/` に検証ログ、保存・再読込プロジェクト、書出しWAV、再生音声、画面PNGを生成します。ファイルdialogのテストでは4操作の結果配送、dirty sessionでのキャンセル、invalid path・失敗・retry、pending picker中の編集／I/O／終了防止、未対応時のbrowserを確認します。macOSの専用probeは共通APIのsingle/multi/save・キャンセル・owner終了を、Resonara本体は別プロセスのGUIで4導線の表示・選択・キャンセルを確認しています。SWSはstd/legacyのtarget compileまでで、Scarlet実機のサービス応答は未検証です。

テストではミックス値、Mute/Solo/Pan/Master、分割後の44.1/96kHz再生一致、保存・書出し、各PCM幅、不正データ、Undo/Redo、キャンセル、非同期I/O、テキスト入力とショートカット、フェーダー、ElementTree上のポインター配送を検証します。スレッド単位の計測allocatorでrenderを1000回実行し、確保・解放ゼロを検査します。

5分4秒の実録音を使った8トラック負荷試験のライセンス、再現方法、測定値は[実音声テスト](audio-fixture.md)を参照してください。音声データと生成物はGit管理対象外です。CPUミックス性能、UIモデル・レイアウト性能、画面上の動作確認、実機オーディオ性能は区別して記録します。

2026-10-01のLinuxクラウド検証では固定flakeの評価に成功しましたが、コンテナーがprivate mount namespaceを許可しないため`nix develop`の起動は未成功です。同じ固定Scarlet Rustを直接起動した環境ではビルド・テスト・ALSA出力に成功しています。制限された環境でのGUI検証には許可された既存デスクトップを使い、セキュリティ設定を変更していません。

Mac移行では既存Nix経由のdebug/releaseビルドと125テストが通過し、Apple M3 ProのMetal GPUで起動を確認しました。ユーザーの操作でCoreAudioの出音も確認済みです。ScrollView操作の重さ、途中起動の汎用`UI: RenderError`は未解決で、実機フレーム間隔・レイテンシ・ドロップアウトは未計測です。[検証記録](validation.md)と[UI計測の限界](ui-performance.md)を参照してください。
