# 素材の帰属

assets/ の各ファイルの横に `<ファイル名>.attribution` を置き、この表に 1 行足す。`cargo xtask assets` が検査する。
一緒に作ったファイルのフォルダー（アプリのアイコンの各サイズなど）は、フォルダーの `LICENSE.txt`（`SPDX-License-Identifier:` の
行が要る）で中のファイル全部の代わりにでき、この表にはフォルダーで 1 行（`assets/app-icon/`）。

```
author: 作者名
source: 入手元の URL、またはオリジナルなら "original"
license: CC0-1.0
```

使えるライセンス（ArtCraft の決まり、storytold/craft-contrib の standards/licences.md と同じ。式のどの識別子もこの一覧にあること）:

- ISC
- MIT
- BSD-2-Clause
- BSD-3-Clause
- Apache-2.0
- Apache-2.0 WITH LLVM-exception
- Unicode-3.0
- Zlib
- BSL-1.0
- 0BSD
- Unlicense
- IJG（Independent JPEG Group の成果に基づくことも書く）
- NCSA
- CDLA-Permissive-2.0
- CC0-1.0
- CC-BY-4.0
- CC-BY-SA-4.0
- OFL-1.1
- Ubuntu-font-1.0
- Bitstream-Vera
- LicenseRef-Public-Domain（前の書き方の LicenseRef-PublicDomain も通る）
- MPL-2.0（改変せずに使う場合のみ。コピー・改変・`[patch]` はしない）

Adobe Encore の素材（テンプレート、ボタン、背景、アイコン、フォント、サンプル）は一切使わない。

## 一覧

| パス | 作者 | ライセンス | 出典 |
|---|---|---|---|
| assets/icons/photocraft-48.png | PhotoCraft のオーナー（ArtCraft で描いた原画をベクター化した PhotoCraft のアプリのアイコン） | MIT OR Apache-2.0 | [PhotoCraft の assets/app-icon（0fb40c5）](https://github.com/storytold/photocraft/blob/0fb40c534a8f2ca2e1aa6182f7ab06ae9fbed32e/assets/app-icon/hicolor/48x48/apps/ai.storyteller.photocraft.png)。改変なし。ツールバーの「メニューを PhotoCraft で編集」 |
| assets/app-icon/ | DiscCraft プロジェクト（ビーバーのアプリのアイコン。2026-11-20 に作者が Google の Gemini の画像生成で作った 1024 × 1024 の原画 disccraft.png と、そこから `cargo xtask icons` で作った各サイズ: hicolor/、disccraft.ico、disccraft-1024.png、disccraft.icns。フォルダーの LICENSE.txt） | MIT OR Apache-2.0 | このリポジトリ。プログラムのウィンドウと exe、インストーラーとショートカット、macOS のアプリ、Linux のデスクトップ登録・AppImage・Flatpak のアイコン |
| docs/quality/ | Sveriges Television AB（SVT）の SVT Open Content Video Test Suite 2022 – Natural Complexity （waterfall と smithy、Rec. 709）から作った画質の比べの絵（縮小、DiscCraft と ffmpeg での圧縮、切り抜き、2 倍の拡大。元の映像と、それぞれの作り方の絵を 1 枚ずつ。フォルダーの LICENSE.txt） | CC-BY-4.0 | ftp://svtopencontent.svt.se/pub/svt_videotestsuite_natural_complexity/REC709/ （ライセンスは同じフォルダーの説明書 v1.3 にある）。docs/quality.md / .ja.md の「見た目の比べ」 |
