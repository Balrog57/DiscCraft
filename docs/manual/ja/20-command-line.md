# 20. コマンドラインとスクリプト

[目次](README.md) ・ 前の章: [19. キーボードショートカット](19-shortcuts.md#19-キーボードショートカット) ・ 次の章: [21. AI エージェントから使う（MCP）](21-mcp.md#21-ai-エージェントから使うmcp)

> **この章でできること**
>
> - コマンドラインでプロジェクトを作り、ビルドする
> - ビルドしたディスクの構造を検査する

GUI と同じ操作は `disccraft-cli` からでもできる（ビルド、プロジェクトの検査、スクリプトの実行）。Windows では
`disccraft.exe` と同じフォルダー（インストールしたなら `C:\Program Files\DiscCraft`）にある。macOS では別のダウンロード
（`disccraft-cli-…-macos-universal.zip`）、Linux のパッケージではコマンドとして入り、AppImage は最初の引数に `disccraft-cli` を
付けると動く。

```
disccraft-cli commands [--json]
disccraft-cli exec <project.dcproj> <command> [params-json]
disccraft-cli run <project.dcproj> <script.jsonl>
disccraft-cli inspect <project.dcproj> [--json]
disccraft-cli build <project.dcproj> --out <dir>
disccraft-cli build <project.dcproj> --iso <file> [--cache <dir>] [--audio-language ja]
disccraft-cli build <project.dcproj> --ddp <dir>
disccraft-cli build-from <ディスクのフォルダー | .iso> --iso <file> | --out <dir> | --ddp <dir> [--name <名前>]
disccraft-cli bd-chapters <D: | ディスクのフォルダー | .mpls> [--playlist 1 | --all] [--json | --ogm]
disccraft-cli check-disc <ディスクのフォルダー | .iso | DDP のフォルダー> [--json]
disccraft-cli disc-info [--recorder E:]
```

- `commands` はエンジンのコマンドの一覧（ID、表示名、メニューの場所、ショートカット、パラメータ）。`--json` で JSON。
  同じ一覧は [25. コマンドの一覧](25-commands.md#25-コマンドの一覧) にもある
- `exec` はコマンド 1 つを実行して結果を JSON で出す。変更はプロジェクトのファイルに保存する: コマンドラインで指定した
  もの、`file.saveAs` のあとは新しいほう
- `run` は JSON Lines のスクリプトを実行する。1 行が 1 コマンドで `{"command": "...", "params": {...}}`。
  `#` と `//` で始まる行は無視。スクリプトは 16 MB まで。最後に残った変更は、そのときスクリプトがいるプロジェクトのファイルに保存する:
  `file.open` か `file.saveAs` のあとはそのファイルで、コマンドラインで指定したものではない。スクリプトの中の `file.open` と
  `file.new` は保存していない変更を捨てるので、その前に `file.save` を置く
- `inspect` はプロジェクトの要約（`--json` で `project.inspect` の JSON）
- `build` は `--out` でフォルダー、`--iso` でイメージ、`--ddp` で DVD の DDP イメージ（そのフォルダーに）を作る。
  `--cache` で変換した素材の置き場所を、
  `--audio-language` で言語の付いていない音声の言語（ISO 639-1）を指定する。書き込み先のドライブの空きが、ディスクと変換の分より
  少ないときは、始める前に標準エラー出力の警告で知らせる（`warning: the build needs about 23000 MiB, …`）。必要な大きさは
  見積もりなので、ビルドは続ける
- `build-from` は、プロジェクトなしで、前に作ったディスクから作る（ビルドパネルの **ソース** と同じ。[14.6](14-build.md#146-出力について)）: ディスクのフォルダー（`VIDEO_TS` か `BDMV` のあるフォルダー、そのフォルダー、ドライブ）から `--iso` でイメージ、`--ddp` で DVD の DDP イメージ。イメージ（`.iso`）から `--out` でディスクのフォルダー、`--ddp` で DVD の DDP イメージ。DVD か Blu-ray かはソースのとおり。`--name` でフォルダーから作るイメージのボリューム名（なければイメージのファイル名から）
- `bd-chapters` は Blu-ray のプレイリストの一覧（長さ、チャプターの数、クリップ）と、いちばん長いメインのプレイリストのチャプター（始まりの時刻と長さ）を出す。

  > **詳しく**
  >
  > - ドライブのディスク（`D:`）、ディスクのフォルダー、その `BDMV` か `PLAYLIST` のフォルダー、`.mpls` ファイル 1 つのどれでもよい
  > - `--playlist 2` でほかのプレイリスト、`--all` ですべてのプレイリストのチャプター、`--json` で全部を秒の JSON、`--ogm` で OGM のチャプターファイル（`CHAPTER01=00:00:00.000`）の形
  > - 同じ映像の Blu-ray と同じ位置にチャプターポイントを置くときに使える
  > - 読むのはプレイリストだけ（暗号化されたディスクもプレイリストは暗号化されていないが、その映像は使えない）
- `check-disc` は、ビルドした DVD-Video か Blu-ray（HDMV）のディスクの構造を、再生や書き込みの前に検査する。プロジェクトなしで
  できたディスクをそのまま読み、見つけた壊れた参照や範囲を、ファイルとその中の対象と一緒にすべて出す。エラーがあれば
  終了コード 1 で終わる（スクリプトがそこで止められる）。何も書かない。

  > **詳しく**
  >
  > - ビルドした出力先のフォルダー、その `VIDEO_TS` か `BDMV` のフォルダー、イメージ（`.iso`）、DDP イメージのフォルダーの
  >   どれでもよい。イメージはその中を直接読み、ファイルはフォルダーと同じ名前で出す（`VIDEO_TS/VTS_01_0.IFO`、
  >   `BDMV/PLAYLIST/00001.mpls`）
  > - DVD-Video: 各 IFO とその BUP（あるか、同じか、自分の大きさの欄とファイル、中のすべての表）、`VIDEO_TS.IFO` が挙げる
  >   タイトルセット、各タイトルのタイトルセット・タイトル番号・チャプターの数、各 PGC のプログラムとセル（各セルが VOB の
  >   ファイルの中にあり、VOBU の頭で、その VOB とセルの NAV パックがあるか）、VOBU とタイムのマップ、コマンドとメニューの
  >   ボタンのジャンプとリンク（タイトル、メニュー、PGC、プログラム、行、ボタン）、イメージなら各タイトルセットと VOB の位置
  > - Blu-ray: `index.bdmv`、`MovieObject.bdmv`、各プレイリストとクリップ情報のファイル（あるか、中のすべてのブロックがファイルに
  >   収まるか、`BACKUP` の写しと同じか）、ファーストプレイ・トップメニュー・各タイトルからムービーオブジェクトへ、コマンドの
  >   ムービーオブジェクト・タイトル・プレイリスト・マーク、各プレイアイテムのクリップ情報とストリームのファイルと、IN と OUT が
  >   クリップの中にあるか、各チャプターマークがそのプレイアイテムの中にあるか、ストリームのファイルがクリップの言う長さあるか、
  >   メニューのボタン（既定のボタン、隣、絵、コマンド）
  > - 問題はエラーか警告で、種類（`missing-file`、`truncated`、`parse`、`backup`、`reference`、`range`、`size`、`layout`）と
  >   合わなかった数を付けて出す。たとえば
  >   `error   [range] BDMV/PLAYLIST/00000.mpls, mark 2: at 135000 (45 kHz), outside play item 1's IN 0 to OUT 90000`。
  >   `--json` で同じものを JSON に（`checked` と、`severity`・`kind`・`file`・`object`・`message` を持つ `problems`）
  > - 通ったディスクは、上に挙げた構造が正しい。プレーヤーで再生できるかは別の確かめ（[13. プレビューする](13-preview.md#13-プレビューする)
  >   とプレーヤー）で、書き込んだディスクがイメージと同じに読めるかも別（[14. ビルドする](14-build.md#14-ビルドする) の `verify`）
  > - ほかのツールで作った DVD も、フォーマットの範囲で読む（表の並び、タイトルセットのメニューとその `VTS_xx_0.VOB`、
  >   セルや副映像ストリームの欄の値、ほかのオーディオとビデオの属性、`VIDEO_TS.VOB` のないコマンドだけの VMGM、セルのコマンド
  >   など、DiscCraft の書かない形も）。DiscCraft の扱わない構造（複数のアングルのセルなど）は `parse` のエラーとして出す。
  >   タイトルセットへのジャンプ（そのメニューとタイトル）と VMGM のタイトルメニューへのジャンプも行き先があるかを、セルが指す
  >   セルのコマンドもあるかを見る。こうしたディスクは、プレビュー（`preview.open` の `path`）でもタイトルセットのメニューから
  >   動き、タイトルを終えたとき（`finish`）とメニューの時間切れに、セルのコマンドが走る
- `disc-info` は、レコーダーに入っているディスクについてドライブが答えることを出す: DVD+R と DVD+RW のメディア ID、空か、
  追記できるか、閉じているか、セッションの数、トラックごとの始まりと大きさ、予約されているか、空か、次に書く位置、最後に
  書いたセクター、2 層のディスクなら 1 層目（空の DVD+R DL に前に止まった書き込みがあるかも）、書き換え型のディスクならドライブがフォーマットできる大きさ。何も書かない。書き込みに失敗したディスクに何が残ったかを調べるときに使う（Windows。`recorders` と
  `burn` は [ビルドする](14-build.md#14-ビルドする) にある）
