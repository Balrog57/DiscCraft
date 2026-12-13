# disccraft-lossless

古い、劣化のない映像の形式のデコーダー: QuickTime Animation（`rle `）、HuffYUV（`HFYU`）、UT Video（`ULY0`・`ULY2`・
`ULY4`・`ULRG`・`ULRA` と、BT.709 の `ULH0`・`ULH2`・`ULH4`）。入れ物から取り出した 1 フレームを、Y'CbCr の面か RGBA の絵にする。
入れ物からフレームと設定（AVI・Matroska の extradata、QuickTime の stsd）を取り出すのは disccraft-transcode
（`own_source` / `own_video`。M6.792）。

- 資料（どれも形式を文で説明したもの。multimedia.cx は 2026-12-13 に応答がなく、web.archive.org の写しで読んだ）:
  - Mike Melanson「Description of the Apple Quicktime Animation (RLE) Format」v0.3（2004-12-10、
    <https://multimedia.cx/qtrle.txt>）: フレームの頭、行ごとの飛ばしと連続、ビット数ごとの画素。
  - Roberto Togni「Description of the HuffYUV (HFYU) Codec」v0.8（2003-03-24、<https://multimedia.cx/huffyuv.txt>）:
    版 2 の extradata、符号の長さの表、左・勾配・中央値の予測、画素の順。
  - MultimediaWiki「Ut Video」（2011-12-10、<https://wiki.multimedia.cx/index.php/Ut_Video>）: extradata、
    フレームの情報、スライス、面の順、符号の長さの表。
  - Apple「QuickTime File Format」: 映像のサンプルの説明（深さとカラーテーブル）。
- 資料がはっきり言わないことは、ffmpeg に作らせたファイル（`tests/ffmpeg_lossless.rs`。形式、予測、フィールド、スライスの
  組み合わせ）をこちらで読み、ffmpeg のデコードとビット単位で比べて決めた（ルール 9 の外部オラクル。ffmpeg の
  ソースは読んでいない）:
  - HuffYUV と UT Video: ビット列は 32 ビットのリトルエンディアンの語で、上のビットから読む。符号は、いちばん長いものに 0 から
    順に割り当て、短くなるごとに半分にして続ける。同じ長さの中では、HuffYUV は値の小さい順、UT Video は値の大きい順。
  - HuffYUV: extradata の 2 バイト目の 0x10 はフィールド 2 枚、0x20 はプログレッシブ、どちらもなければ高さで決める
    （288 行を超えればフィールド 2 枚）。フィールド 2 枚の絵では「上の行」は 2 行上。行の 1 つ目の標本の「上の前」は、走査の順で
    1 つ前の標本（いちばん初めは 0）。
  - UT Video: 予測は 128 から始める。勾配では、どの行も 1 つ目の標本を上の標本だけから。中央値では、2 行目の 1 つ目の標本を上の
    標本だけから、ほかは中央値で。フィールド 2 枚（フラグ 0x800）は、幅が 2 倍の行が半分の数だけある絵として読む。
    スライスの切れ目は高さ × i ÷ 枚数で、4:2:0 の輝度では 2 行の倍数に切り下げる（フィールド 2 枚ならさらに倍）。
    RGB の B と R は、G との差に 128 を足したもの。符号の長さ 0 は、面が 1 つの値だけで、何も符号化していない印。
    255 は使わない値。
  - Animation: 深さ 40 は 8 ビットのグレーで、0 が白。8 ビットの飛ばしと連続は 4 画素を 1 つと数える。ファイルにカラーテーブルが
    なければ、QuickTime の既定の 256 色。
- 読まないもの（「対応していない」と返す）: Animation の 1・2・4 ビット、HuffYUV の版 1（符号の表がファイルに入っていない）、
  ffmpeg だけの変種の `FFVH`、UT Video の 10 ビット（`UQ..`）と T2（`UM..`）。
- 壊れたデータ: 読む数はすべて確かめる。大きさ、スライスの数、符号の表には上限がある。切ったフレーム、書き換えたフレームと
  extradata で落ちないことを確かめている（`tests/hostile.rs`）。
- 速さ（2026-12-13、雑音を足した 1080p の 1 フレーム、24 コア）: Animation 6 ms（1 スレッド）、HuffYUV 19〜28 ms、UT Video
  3〜6 ms。UT Video の面とスライスは独立しているので、スレッドに分ける（M6.793）。HuffYUV は 1 本のビット列なので、分けるのは
  予測を戻す所だけ。どちらも 12 ビットの表で 2 つの値を一度に読む。
