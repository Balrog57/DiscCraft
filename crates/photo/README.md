# disccraft-photo

PhotoCraft 連携と、画像のファイルの読み込み。PSD / PSB / `.pcraft` の合成とレイヤー（メニューのページ、ボタンの部品）、
写真と図（SVG）を、DiscCraft のスライドショーとメニューで使う sRGB の絵にする。

- 書類と、ふつうの画像は PhotoCraft の公開 API（`photocraft-io` / `-doc` / `-compose`）で読む。
- 色が sRGB でない写真と、HEIC / AVIF は `still` モジュール（M6.797）: ファイルの頭だけを見て見分け、
  craft-libs の `craft-image-codecs` でデコードし、`craft-cms` で sRGB にする（相対的な色域を維持、黒点の補正あり）。
  PhotoCraft の書類（RGB の PSD）は、書類の色のまま合成してから同じように sRGB にする。
- `craft-image-codecs` と `craft-cms` は、PhotoCraft の使う craft-libs のコミットに合わせる（同じものを 2 つ入れないため）。

## 見分けに使った資料

`still` が自分で読むのは、色のことが書かれたヘッダーだけ。

| 形式 | 資料 |
|---|---|
| PNG の `iCCP` | W3C PNG 仕様 第 3 版 11.3.2.3 |
| JPEG のマーカー、フレームのヘッダー | ITU-T T.81 B.1.1、B.2.2 |
| JPEG の APP2 と TIFF のタグ 34675 のプロファイル | ICC.1:2022 Annex B |
| TIFF の PhotometricInterpretation | TIFF 6.0 §2、§16 |
| WebP の `ICCP` | RFC 9649 §2.7 |
| PSD のイメージリソース 1039 | Adobe Photoshop File Formats Specification |
| Exif の色空間、互換性の指標 `R03`（DCF オプション色空間 = Adobe RGB） | CIPA DC-008（Exif 2.32）4.6.3、4.6.5、4.6.7 |

## 確かめ方

- `tests/still_colours.rs`: Adobe RGB の 4 色を、定義（ガンマ 563/256 と原色）から手で計算した sRGB の値と比べる（差は 1 以内）。
- `tests/data/four_colours.heic` は Windows の HEIF エンコーダー、`four_colours.avif` は ffmpeg（libaom）で、自分で描いた
  4 色の絵から作った。ffmpeg の読む色と同じ。
- HEIF の適合試験の絵（Nokia の公開しているもの。リポジトリには入れない）の、1 枚の絵とタイルに分かれた絵 5 枚で、ffmpeg との
  PSNR は 44〜45 dB（色の補間と丸めの差）。
