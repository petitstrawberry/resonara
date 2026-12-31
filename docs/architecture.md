# 構成とリアルタイム制約

- `resonara-core`: プロジェクト、非破壊クリップ編集、音声読込・WAV書出し・保存、ミックスエンジン・メトロノーム。ScarletUI、CPAL、ALSAへ依存しない。
- `resonara-platform`: Linux/macOSではCPAL、ScarletではSASのストリーム所有・PCMリングへの送信。
- `resonara-app`: ScarletUIのUI、SGFX波形描画、キャッシュした波形ピーク、非線形フェーダー・メーター、Panノブ、操作履歴。将来はScarlet用のUIプラットフォームを選択できる構造。

クリップと原音声のスナップショットは制御スレッドで準備し、再生中の変更をコールバック境界で交換します。古いスナップショットも制御スレッドで解放します。レンダーループにはMutex/RwLock、メモリ確保・解放、ファイルI/O、ログ出力はありません。ミキサー、メーター、位置、エラーの受け渡しはアトミック。CPALやOSドライバー内部の処理まで確保ゼロを保証するものではありません。

音声エンジンは開始前にDAGをコンパイルし、既定128フレームの内部ブロックごとに各ノードを1回だけ処理します。共有ノードの出力を複数の送信先で読み、Masterから再帰的に同じ処理を実行し直しません。バッファとDelayの状態は事前確保し、最終参照後のバッファ領域を再利用します。UIはこのスケジューラーで保存済みのtrack／insert／send／bus→masterを再生します。

トラック／Auxごとにインスペクターから出力先、直列insert、sendを編集できます。Logicの流れに合わせ、Busを接続経路、Auxを受け側チャンネルとして表示します。OUTPUT／SENDSで「New Bus → Aux」を選ぶと経路と受け側を同時に作成・接続し、既存の宛先は「Bus N → チャンネル名」で表示します。ミキサーの「+ Aux」から手動作成も可能です。AuxのINPUTには受信Bus番号を表示します。同じAuxをmain output接続でsubgroup、send接続でeffect returnとして使え、両方を同時に受け取れます。既存の縦型フェーダー、Pan、左右メーターは共通です。

- OUTPUTでStereo Outまたは別のBusを選択。INSERTSの空スロット（Stereo Outにもあります）から内蔵DSP、Resonara Gain、Resonara Freeverb、またはインストール済みのCLAP・Audio Unitを選択。スロットには名前・電源・メニューを表示し、名前クリックでエディター、電源でbypass、右クリック／メニューから順序変更と削除を行います。ドラッグでも並べ替えられます。エディターはセッション上のシートです。Delayは100% wetのdevice-rate sample delayです。
- SENDSは空スロットをクリックして宛先を選択。各sendを1行にまとめ、宛先・dB値・小さなgainノブ・メニューだけを表示します。Pre/Post Pan、bypass、削除、正確なレベル入力はメニューで設定。send量はdB値を併記し、再生中にatomic更新、ドラッグ1回をUndo1回として扱います。メニューのShow receiverでreturnのインスペクターへ移動します。Preはinsert後・fader前、Post Panはfader/pan後。Auxにもinsert/send/outputを設定できます。
- Aux削除はインスペクターの名前横「⋯」メニューから行います。Bus削除では依存するmain outputをStereo Outへ戻し、そのBus宛のsendを削除。Undo/Redoで全ルーティングと選択を復元します。フィードバック循環はDelay、disabled sendを含め拒否し、失敗した変更は履歴や再生状態を変えません。
- ルーティング・insert・send宛先／pre-post切替は制御スレッドでgraphを準備し、再生位置を維持して交換します。リージョンだけの編集は音源snapshotを交換し、CLAP画面とDSPを維持します。通常のgain/pan/muteとsend gainは再生中にatomic更新し、再コンパイルしません。保存・再読込・WAV書出しは同じsession routingを使用し、旧JSONは従来のtrack→masterとして読み込みます。

コアの `Engine::with_graph` による明示的なDAGも使用可能です。CLAPは汎用パラメーターとopaque stateを保存し、インストール済みエフェクトも読み込みます。標準リバーブ [Resonara Freeverb](../plugins/resonara-freeverb/README.md) はmacOSとScarletで共通のScarletUI専用画面を使い、5つのノブ・数値入力・プリセット選択を備えます。CLAPの埋め込みGUIから即時反映し、Undoや再生中の変更にも対応します。macOS/Linuxの通常ビルドは実行ファイルの隣の `plugins/` にDSPを生成するため、実行ファイルを移動する際はこのフォルダーも同梱してください。Scarletのimage builderは `/usr/lib/clap/` に配置します。Scarlet側の通常image recipeには[Resonara bundle](../platforms/scarlet/README.md)を含めて、本体とプラグインを一緒に配置してください。macOSではインストール済みのAudio Unit（v2 APIから使えるステレオエフェクト）も同じように使え、専用画面・状態の保存・Undoに対応します。プラグインの遅延はトラック・Bus・send間で自動的に揃え、書き出しでは先頭の遅延分を取り除きます。サイドチェイン入力のあるプラグインでは、画面のタイトルバーかスロットの右クリックメニューから、トラックまたはBusをソースに選べます。MIDI、エフェクトtail延長は未対応です。制限・ビルド・検証は[CLAPホスト](clap-host.md)を参照してください。API、信号順序、制限、テストとスケール試験は[音声グラフ](audio-graph.md)に記載しています。

Scarlet版はネイティブstdターゲットでSWS UIとSAS音声アダプターを選択します。Git依存・既存vendorパッチを保持し、ネイティブstdでファイルI/Oを共有します。ビルドとQEMU実行の手順、音声の制約、検証段階は[Scarlet移植](scarlet-port.md)を参照してください。クロスビルド成功と実機動作は区別します。

Open／Save As／Audio Import／ExportはScarletUIの共通`file_dialog::FileDialog` APIを使用します。macOSではowner windowに紐付けたNSOpenPanel／NSSavePanelを非同期で表示し、初期フォルダー・保存名・操作に応じた拡張子filterを渡します。選択中は競合する編集・追加I/O・終了を防ぎ、キャンセルではproject・保存先・dirty状態を維持します。保存後のOpen／終了の継続はキャンセル・失敗で解除し、失敗を表示して再操作できます。OS固有コードはアプリ・音声コアへ持ち込みません。

Linuxのnative backendは未実装で`Unsupported`を返し、既存のアプリ内ブラウザーを使用します。ScarletUIのSWS backendは既存Files/sbusのsingle open/save request/replyを再利用しますが、providerに複数選択・任意extension filter・caller window・remote cancelがありません。Resonaraが要求する拡張子filterには`Unsupported`を返してbrowserへフォールバックします。Scarlet上のResonara本体の音声・クロスビルド対応を意味しません。

ScarletUIの固定Git revは`042f300d04454330155f63d6dfc3c94d8e7c0a97`です。SWS protocol、SWS client、SAS client とアプリの runtime はScarletUIが要求する Scarlet `b0527aaccc1a08e2e9a7899a5f9302628de9c29a` を共有し、型とリンクの二重化を避けています。全 UI crate は同じ Git source です。`scripts/check-dependencies` が lockfile の protocol、UI、runtime pins を確認します。
