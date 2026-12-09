# disccraft-transcode

素材を読み、DVD / Blu-ray に入る形（MPEG-2 / H.264 の映像、WAV の音声）に変換する。Blu-ray を読み込むときに、
ディスクのクリップからストリームを取り出すのもここ（字幕 `bd_subtitles`、音声 `bd_dts` / `bd_ac3`）。

各モジュールの資料と確かめ方は、そのモジュールの先頭のコメントに書く。Blu-ray の音声の取り出しは次のとおり。

- DTS のコア（M6.591、`bd_dts`）: ETSI TS 102 114 V1.2.1 の 5.3（コアのフレームの見出し: 同期語 7FFE8001、FTYPE、
  SHORT、CPF、NBLKS、FSIZE、SFREQ の Table 5.5）と 7（拡張のサブストリーム。読み飛ばす）。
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
