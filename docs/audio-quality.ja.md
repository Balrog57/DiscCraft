[English](audio-quality.md) | 日本語

# 音質の比べ（AC-3、変換前を 100 % としたとき）

DiscCraft がディスクに合わない音（FLAC、AAC、MP3、Ogg など）を変換した AC-3（Dolby Digital）の音を、変換前の音と比べた
結果です。[画質の比べ](https://github.com/mOqOm/DiscCraft/blob/main/docs/picture-quality.ja.md) と同じく、変換前を 100 % として、
下がった分をマイナスで書いています。0 % に近いほど元の音に近い音質です。ディスクにそのまま入る音（48 kHz の WAV、AC-3 など）は
変換しないので、下がりません。

- 測り方: 人が聞いて元の音とどれだけ同じに聞こえるかを点数にする方法（Google の ViSQOL v3、オーディオのモード）。点数は
  MOS-LQO（1〜5、大きいほど良い）で、同じ音どうしを比べると 4.73 になります。4.73 を 100 %、1 を 0 % として、下がった分 =
  （4.73 − 点）÷（4.73 − 1）× 100 で書いています。
- 変換: DiscCraft のふつうの設定（ステレオは 192 kbit/s、48 kHz）。素材の音を FLAC にしてビルドした DVD の VOB から、AC-3 を取り出しています。
- 比べる相手: ffmpeg の AC-3 エンコーダー（`ac3`）の 192 kbit/s（DiscCraft と同じ）と 448 kbit/s（DVD の AC-3 の上限）。
- どの AC-3 も同じデコーダー（ffmpeg）で戻し、時刻をそろえてから比べています。
- 素材: 下の 6 つ（各 11 秒、48 kHz、16 ビット、ステレオ）。
- 測った日: 2026 年 12 月 9 日。「以前」は AC-3 のエンコーダーの作業の前（2026 年 12 月 8 日の版）、「今」は作業の後です。

目安（点数の 1〜5 は、人が聞いて付ける点数と同じ 5 段階です）:

| 点（MOS-LQO） | 下がった分 | 聞こえ方 |
|---|---|---|
| 4.73 | 0 % | 元の音と同じ |
| 4 | −20 % | 良い |
| 3 | −46 % | ふつう |
| 2 | −73 % | 悪い |

## AC-3（ステレオ、192 kbit/s）

| 素材 | 以前 | 今 | ffmpeg 192 kbit/s | ffmpeg 448 kbit/s |
|---|---|---|---|---|
| オーケストラ | −33.6 % | **−1.6 %** | −2.0 % | −0.9 % |
| 弦楽四重奏 | −51.3 % | **−0.2 %** | −0.2 % | 0 % |
| チェンバロ | −5.6 % | **−0.7 %** | −4.1 % | −1.0 % |
| ギター | −19.2 % | **−0.4 %** | −1.7 % | 0 % |
| ドラムの入った曲 | −41.2 % | **−0.2 %** | −0.2 % | 0 % |
| 話し声 | −25.8 % | **−0.7 %** | −2.8 % | −2.5 % |
| **平均** | −29.4 % | **−0.6 %** | −1.8 % | −0.7 % |

点数（MOS-LQO）:

| 素材 | 以前 | 今 | ffmpeg 192 kbit/s | ffmpeg 448 kbit/s |
|---|---|---|---|---|
| オーケストラ | 3.48 | **4.67** | 4.66 | 4.70 |
| 弦楽四重奏 | 2.82 | **4.72** | 4.72 | 4.73 |
| チェンバロ | 4.52 | **4.71** | 4.58 | 4.70 |
| ギター | 4.01 | **4.72** | 4.67 | 4.73 |
| ドラムの入った曲 | 3.20 | **4.72** | 4.73 | 4.73 |
| 話し声 | 3.77 | **4.71** | 4.63 | 4.64 |
| **平均** | 3.63 | **4.71** | 4.66 | 4.71 |

## 48 kHz でない音（CD の 44.1 kHz など）

ディスクの音は 48 kHz なので、CD の 44.1 kHz や DV の 32 kHz の音は、AC-3 にする前に 48 kHz にします。上の 6 つの素材を
44.1 kHz の 16 ビットにしてから（ffmpeg の soxr の最高精度で）DiscCraft に入れ、DiscCraft が 48 kHz にした音（AC-3 にする前）を
元の 48 kHz の音と比べました。比べる相手は、同じ 44.1 kHz の音を ffmpeg の soxr の最高精度で 48 kHz にしたものです。

| 素材 | 以前 | 今 | ffmpeg（soxr、最高精度） |
|---|---|---|---|
| オーケストラ | −4.3 % | **−0.3 %** | −0.3 % |
| 弦楽四重奏 | −5.4 % | **0 %** | 0 % |
| チェンバロ | −1.6 % | **−0.3 %** | −0.3 % |
| ギター | −6.0 % | **0 %** | 0 % |
| ドラムの入った曲 | −15.8 % | **0 %** | 0 % |
| 話し声 | −7.9 % | **−1.4 %** | −1.6 % |
| **平均** | −6.8 % | **−0.3 %** | −0.4 % |

「以前」は 2 つのサンプルの直線補間（以前の DiscCraft の変換）を同じ位置で計算したものです（オーケストラで、以前の版の実際の
出力と同じ SNR になることを確かめました）。直線補間は高い音を落とし（44.1 kHz の音で 8〜12 kHz が 1.4 dB、18〜20 kHz が 4.9 dB）、
折り返した音を足していました。今は帯域を制限した補間（カイザー窓の sinc）で、20 kHz まで平らです。

## 素材

| 素材 | 中身 | 出典とライセンス |
|---|---|---|
| オーケストラ | グリーグ「ペール・ギュント」第 1 組曲から「山の魔王の宮殿にて」（シンバルの入った全合奏） | Musopen Symphony の演奏、パブリックドメイン（[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Grieg_-_Peer_Gynt_Suite_No._1,_Op._46_-_IV._In_the_Hall_of_the_Mountain_King_%28Musopen_Symphony%29.flac)） |
| 弦楽四重奏 | ハイドン 弦楽四重奏曲「ひばり」第 1 楽章（静かで、音の多くが小さい） | Musopen String Quartet の演奏、パブリックドメイン（[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Haydn_-_String_Quartet,_Op._64_No._5_in_D_major_%27The_Lark%27_-_I._Allegro_moderato_%28Musopen_String_Quartet%29.flac)） |
| チェンバロ | ダカン「かっこう」 | Richard D Siegel の演奏、[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/)（[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Louis-Claude_Daquin_Le_Coucou.flac)） |
| ギター | アルベニス「アストゥリアス（レイエンダ）」 | Michael Laucke の演奏、パブリックドメイン（[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Legend_%28Leyenda%29_performed_by_Michael_Laucke.flac)） |
| ドラムの入った曲 | 「Speakeasy」 | Peeeeet、[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/)（[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Speakeasy.flac)） |
| 話し声 | 男声と女声の英語の読み上げ（雑音のない録音） | C. Valentini-Botinhao、Noisy speech database for training speech enhancement algorithms and TTS models（University of Edinburgh、2017）のきれいな音のテストセット、[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)（[DOI 10.7488/ds/2117](https://doi.org/10.7488/ds/2117)） |

どれも、ここには点数だけを載せていて、音そのものは配っていません。

## 何を直したか

- AC-3 のエンコーダー（craft-libs の craft-audio。DiscCraft はこの改善を載せた版を使っています）:
  - 短い変換（ショートブロック）を、音の立ち上がりのところだけで使う。それ以外は長い変換で、低い音まで細かく符号化する
  - ステレオの左右が似ているところは、和と差で符号化する（リマトリクス）
  - ビットが 0 になった周波数の帯を、無音でなく、ほぼ同じ大きさの雑音で戻す（ディザー）
  - ビットレートが高いときは、符号化する帯域を広げる（ステレオ 192 kbit/s で 19.8 kHz から 21.75 kHz、448 kbit/s では AC-3 の上限の
    23.7 kHz まで）
  - 短いブロックでも、帯域の全体を符号化する
  - モノラルの 96 kbit/s とステレオの 448 kbit/s も同じように良くなりました。AC-3 の符号化にかかる時間は 1〜2 割増えます（11 秒の
    音で 0.5 秒が 0.6 秒）
- 48 kHz でない音: 2 つのサンプルの直線補間から、帯域を制限した補間に（上の節）
