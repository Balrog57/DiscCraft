# disccraft-transcode

素材を読み、DVD / Blu-ray に入る形（MPEG-2 / H.264 の映像、WAV の音声）に変換する。Blu-ray を読み込むときに、
ディスクのクリップからストリームを取り出すのもここ（字幕 `bd_subtitles`、音声 `bd_dts` / `bd_ac3`）。

各モジュールの資料と確かめ方は、そのモジュールの先頭のコメントに書く。Blu-ray の音声の取り出しは次のとおり。

- DTS のコア（M6.591、`bd_dts`）: ETSI TS 102 114 V1.2.1 の 5.3（コアのフレームの見出し: 同期語 7FFE8001、FTYPE、
  SHORT、CPF、NBLKS、FSIZE、SFREQ の Table 5.5）と 7（拡張のサブストリーム。読み飛ばす）。
- ビデオに入った DTS（M6.1040、`dts`。フレームを見つけるのと無音のフレームは `disccraft-psmux` の `es::dts`）: 同じ V1.2.1 の 5.3〜5.5
  （AMODE の Table 5.4、LFF、5.4.1 の ABITS: 0 はその帯域にサンプルがない）と、V1.4.1 の 7.4.1（拡張のサブストリームの見出し:
  UserDefinedBits 8、nExtSSIndex 2、bHeaderSizeType 1、見出しの大きさ 8 / 12、フレームの大きさ 16 / 20 ビット）。どちらも ETSI の
  サイトで無料で公開されている。入れ物を読むのは craft-media（公開 API だけ）。他の実装のソースは読んでいない。ffmpeg は、素材を
  作ることと、取り出したフレームがデコードできるかを確かめることだけに使う。
- WAV に入った DTS と Dolby Digital（M6.1073、`coded_words`）: ATSC A/52A（2001-08-20。ATSC のサイトで無料で公開されている）の付属書 B
  （IEC 60958 で送るときの区切り: 見出しの語 Pa 0xF872、Pb 0x4E1F、Pc の中身の種類、Pd の長さ（ビット）、次の区切りまでの 0）。
  IEC 61937 は有料なので見ていない。DTS の区切りも同じ見出しで始まり、そのあとの同期語（ETSI TS 102 114 の 5.3）で見分ける。
  14 ビットの並びは、公開されている 16 ビットの並びを、1 語の下の 14 ビットに順に入れたもの（同期語 0x1FFF 0xE800）。
  ffmpeg は、素材（`-f spdif`、`dca_core`）を作ることと、取り出したフレームがデコードできるかを確かめることだけに使う。
- Flash ビデオ（M6.1074、`flv` と `flv_mp4`）: 「Adobe Flash Video File Format Specification」Version 10.1（2010-08）の付属書 E
  （E.2 の見出し、E.4.1 のタグ、E.4.2 の音、E.4.3 の映像、AVCPacketType と CompositionTime）。Adobe が公開したもので、文書の表示は
  Creative Commons の表示・非営利 3.0（文書を写すときの条件。形式を読むプログラムへの条件はない）。文と図は写していない。2023 年からの拡張
  （4 文字の名前の映像）は、Veovera Software Organization の「Enhanced RTMP」v2（Apache-2.0）で、断るときに名前を言うためだけに使う。
  作る MP4 の表は ISO/IEC 14496-12（ISO のサイトで無料）の箱で、`esds` と `avcC` の中は 14496-1 と 14496-15 の形。
  他の実装のソースは読んでいない。ffmpeg は、同じストリームの FLV と MP4 を作って比べることだけに使う。
- ビデオの中の、取り出せない字幕の名前（M6.1041、`unusable_subtitles`）: ARIB STD-B10 V4.6-E1 の Table 6-32（データ符号化方式記述子 0xFD）、
  ARIB STD-B24 V6.2-E1 の第 1 編第 3 部 9.2（データグループの Table 9-1 と 9-2: 字幕管理データと字幕文データ）と 9.6.1（データ符号化方式 0x0008）、
  第 3 編 5.1（Table 5-1: パケットの中で前に付く見出し）。どちらも ARIB のサイトで無料で公開されている。ETSI EN 300 468 V1.16.1（2019-08。
  ETSI のサイトで無料）の 6.2.41（字幕の記述子 0x59、Table 99）と 6.2.43（文字放送の記述子 0x56、Table 101 と 102: 字幕のページの種類 0x02 と 0x05）。
  Matroska の CodecID は matroska.org。
- Dolby TrueHD の中の Dolby Digital（M6.736、`bd_ac3`）:
  - ITU-T H.222.0 v9（08/2023。ITU のサイトで無料で公開されている）: 2.4.3.6 / 2.4.3.7（PES パケットの構文 Table 2-21、
    stream_id の割り当て Table 2-22 の extended_stream_id 0xFD、stream_id_extension の割り当て Table 2-27）。
    Blu-ray が TrueHD と AC-3 のパケットに付ける stream_id_extension の値は公開されていないので、使わない（見分けるのは
    中身だけ）。トランスポートストリームを読むのは craft-media の `mpegts`（公開 API だけ。0xFD のパケットもその PID の
    単位として返すことは、手で書いたストリームのテスト `tests/bd_truehd.rs` で確かめた）。
  - ETSI TS 102 366 V1.4.1（2017-09。ETSI のサイトで無料で公開されている）: 4.1（同期フレームは 1,536 サンプル）、
    4.3.1 / 4.4.1（syncinfo: 同期語 0x0B77、crc1、fscod の Table 4.1、frmsizecod）、Table 4.13（フレームの大きさ）、
    4.4.2.1（bsid は 8 以下が AC-3）、E.1.3.1.6（E-AC-3 の bsid は 16）、6.10.1（CRC の確かめ方: x^16 + x^15 + x^2 + 1、
    同期語を除いて、最初の 5/8 のあとと全体のあとでレジスターが 0）。
  - 他の実装（ffmpeg、libbluray、tsMuxeR など）のソースは読んでいない。ffmpeg は、取り出した `.ac3` が厳しい誤りの
    検出でデコードできるか、E-AC-3 のフレームを作るためだけに使う（外部オラクル、AGENTS.md ルール 9）。
- フレームの並べ方（タイムラインの頭から、プレイアイテムのつなぎ、同じフレームを 2 回入れない）は 2 つで共通（`bd_audio`）。
- M2TS / TS のファイルの Dolby TrueHD と一緒に入っている Dolby Digital（M6.1072、`true_hd_ac3`）: 見分け方は `bd_ac3` と同じ（同期フレームの CRC）。
  新しく使った資料はない。
