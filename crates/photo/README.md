# disccraft-photo

PhotoCraft 連携と、画像のファイルの読み込み。PSD / PSB / `.pcraft` の合成とレイヤー（メニューのページ、ボタンの部品）、
写真と図（SVG）を、DiscCraft のスライドショーとメニューで使う sRGB の絵にする。

- 書類と、ふつうの画像は PhotoCraft の公開 API（`photocraft-io` / `-doc` / `-compose`）で読む。
- 色が sRGB でない写真と、HEIC / AVIF は `still` モジュール（M6.797）: ファイルの頭だけを見て見分け、
  craft-libs の `craft-image-codecs` でデコードし、`craft-cms` で sRGB にする（相対的な色域を維持、黒点の補正あり）。
  PhotoCraft の書類（RGB の PSD）は、書類の色のまま合成してから同じように sRGB にする。
- 大きな JPEG、PNG、TIFF（2,400 万画素以上か、一辺が 8,192 ピクセルより長いもの）と、サムネールの元の絵は `reduced` モジュール（M6.1045）:
  全体を広げずに、要る大きさの 2 倍を下回らない範囲で小さくしながら読む。JPEG は `jpeg` モジュールが、8 x 8 の係数の低いほうだけから
  1/2、1/4、1/8 の絵を作る（プログレッシブも）。PNG は `png` クレートで 1 行ずつ、TIFF は
  `craft-image-codecs` の `TiffBands` で何行かずつ読み（M6.1079）、sRGB にして、覆う画素の平均を取る。ほかの形式（HEIC、AVIF、WebP など）は
  全体を読んでから小さくする: 大きなものを同時に読むのは 2 つまで。JPEG で自分で読まないもの（算術符号、12 ビット、可逆、4 色）と壊れたものも同じ。
- `craft-image-codecs` と `craft-cms` は、PhotoCraft の使う craft-libs のコミットに合わせる（同じものを 2 つ入れないため）。

## 見分けに使った資料

`still` が自分で読むのは、色のことと絵の大きさ（M6.998。大きすぎる絵を、デコードする前に断る）が書かれたヘッダーだけ。

| 形式 | 資料 |
|---|---|
| PNG の `cICP`、`iCCP`、`sRGB`、`gAMA`、`cHRM` と、その順 | W3C PNG 仕様 第 3 版 4.3、11.3.2（`cICP` の番号は ITU-T H.273） |
| JPEG のマーカー、フレームのヘッダー | ITU-T T.81 B.1.1、B.2.2 |
| JPEG の APP2 と TIFF のタグ 34675 のプロファイル | ICC.1:2022 Annex B |
| TIFF の PhotometricInterpretation | TIFF 6.0 §2、§16 |
| WebP の `ICCP` | RFC 9649 §2.7 |
| PSD のイメージリソース 1039 | Adobe Photoshop File Formats Specification |
| 絵の大きさ: PNG の `IHDR`、TIFF のタグ 256 / 257、PSD のヘッダー | 上の各資料 |
| HEIC と AVIF の絵の大きさ（`meta` / `iprp` / `ipco` / `ispe`）、TIFF の向き（タグ 274） | ISO/IEC 23008-12（HEIF。箱の並びは ISO/IEC 14496-12）、TIFF 6.0 §8 |
| 絵の大きさ: GIF の論理画面、BMP の `BITMAPINFOHEADER`、WebP の `VP8X` / `VP8 ` / `VP8L` | GIF89a 仕様 §18、Microsoft の BITMAPINFOHEADER の説明、RFC 9649 §2.5〜2.7 と RFC 6386 §9.1 |
| Exif の色空間、互換性の指標 `R03`（DCF オプション色空間 = Adobe RGB） | CIPA DC-008（Exif 2.32）4.6.3、4.6.5、4.6.7 |

## JPEG を小さく読むのに使った資料

`jpeg` は ITU-T T.81（1992 年 9 月）から書いた: マーカーとヘッダー（Annex B）、ハフマンのベースラインとプログレッシブの復号
（Annex F.2、Annex G.2）、逆量子化と逆 DCT（Annex A.3.3、A.3.4）。1/2、1/4、1/8 の絵は、8 点の DCT の低い 4、2、1 個の係数を、
その点数の逆 DCT に掛けたもの（係数の大きさは点数の比で直す）。色は ITU-T T.871（JFIF の YCbCr）と T.872（Adobe の APP14 の印）、
向きは CIPA DC-008（Exif 2.32）4.6.4 A の Orientation、PNG のインターレースの順と `eXIf` は W3C PNG 仕様 第 3 版 8.1 と
11.3.5.4。PNG の言う大きさがファイルの長さに合うか（M6.1078）は、DEFLATE の一番長い一致（RFC 1951 3.2.5: 2 ビットで 258 バイト）から。
ほかの JPEG や PNG のデコーダーのソースは読んでいない。

## 確かめ方

- `tests/still_colours.rs`: Adobe RGB の 4 色を、定義（ガンマ 563/256 と原色）から手で計算した sRGB の値と比べる（差は 1 以内）。
  PNG に数で書かれた色（M6.1081）は、12 通りのファイルを Edge が表示した色と比べる（差は 2 以内）。
- `tests/data/four_colours.heic` は Windows の HEIF エンコーダー、`four_colours.avif` は ffmpeg（libaom）で、自分で描いた
  4 色の絵から作った。ffmpeg の読む色と同じ。
- `src/jpeg.rs` と `tests/large_pictures.rs`（M6.1045）: 小さく読んだ JPEG を、全体を読んで同じ大きさに平均した絵と比べる。
  `tests/data/jpeg/*.jpg` は、計算で描いた小さな絵を Pillow（libjpeg-turbo）で書いたもの（4:4:4、4:2:2、4:2:0、グレー、RGB のまま、
  リスタート間隔、プログレッシブ、向き 6 の細長いもの）。ほかの画像はテストが自分で描く。
- `tests/damaged_pictures.rs`（M6.1078）: 各種の JPEG と PNG を壊したファイルで、panic も待たされることもないこと。
  `DISCCRAFT_DAMAGED_PICTURES=<1 種類のファイルの数>` で多く読む。
- HEIF の適合試験の絵（Nokia の公開しているもの。リポジトリには入れない）の、1 枚の絵とタイルに分かれた絵 5 枚で、ffmpeg との
  PSNR は 44〜45 dB（色の補間と丸めの差）。
