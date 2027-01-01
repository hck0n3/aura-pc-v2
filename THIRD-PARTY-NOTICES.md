# Third-party notices: karaoke and downloads

Limusic itself is GPL-3.0 ([LICENSE](LICENSE)). The karaoke feature (vocal removal) uses the
components below. The models, ONNX Runtime and DirectML are not part of the app’s executable or installer:
they are downloaded only when the user agrees, on every platform. The only files of this feature in the
Windows installer are the Microsoft Visual C++ runtime DLLs described at the end. Their
full licence and notice texts are stored with them: on Windows in `<app data dir>\runtime\onnxruntime-1.24.4\licenses\`,
on Linux/macOS next to the library in `<app data dir>/runtime/onnxruntime-1.24.4/`.

## UVR MDX-Net models (vocal removal)

- Three models from the same source, selectable in Settings → Karaoke: **UVR-MDX-NET-Inst_HQ_3**
  (Best), **UVR-MDX-NET-Inst_Main** (Balanced) and **UVR_MDXNET_3_9662** (Light).
- From [Ultimate Vocal Remover](https://github.com/Anjok07/ultimatevocalremovergui) by Anjok07 and
  aufr33. UVR is MIT-licensed; its README asks developers who use its models to "honor the MIT
  license by providing credit to UVR and its developers", which this notice, the download dialog
  and Settings → Karaoke do.
- Each model is downloaded from its official source, the `all_public_uvr_models` release of
  [TRvlvr/model_repo](https://github.com/TRvlvr/model_repo), only when the user asks for it, and
  checked against a pinned size and SHA-256 (`crates/karaoke/src/models.rs`).

## Whisper small (dictating in "Ask for music")

- OpenAI's [Whisper](https://github.com/openai/whisper), MIT License, © OpenAI, converted to ONNX and
  quantized by the [onnx-community](https://huggingface.co/onnx-community/whisper-small) (Apache-2.0).
- Downloaded from Hugging Face only when the user asks for it, and checked against pinned sizes and
  SHA-256 sums (`crates/dictation/src/model.rs`). It runs on the user's computer, over the ONNX
  Runtime below.

## ONNX Runtime 1.24.4

- © Microsoft Corporation, MIT License. On Windows, `onnxruntime.dll` from the NuGet package
  `Microsoft.ML.OnnxRuntime.DirectML` 1.24.4, downloaded from the official NuGet feed (pinned size and SHA-256),
  unmodified. On Linux and macOS, downloaded on first use from the official Microsoft release archive
  (pinned size and SHA-256), extracting the unmodified shared library alongside its LICENSE, ThirdPartyNotices.txt,
  and Privacy.md. The [`ort`](https://github.com/pykeio/ort) crate (MIT OR Apache-2.0) is used only as
  the Rust binding.
- Licence and third-party notices: on Windows, `licenses\onnxruntime-LICENSE.txt` and
  `licenses\onnxruntime-ThirdPartyNotices.txt`. On Linux and macOS, stored as LICENSE and ThirdPartyNotices.txt
  in `<app data dir>/runtime/onnxruntime-1.24.4/`.

## Microsoft DirectML 1.15.4 (Windows)

- `DirectML.dll` from the NuGet package `Microsoft.AI.DirectML` 1.15.4, unmodified (pinned SHA-256),
  downloaded on the user's computer from the official NuGet feed at the user's request (only that one
  file is fetched from the package, using HTTP Range requests), under the Microsoft Software License
  Terms for DirectML (`licenses\DirectML-LICENSE.txt`, `licenses\DirectML-LICENSE-CODE.txt`,
  `licenses\DirectML-ThirdPartyNotices.txt`).
- Those terms state: "The software may collect information about you and your use of the software,
  and send that to Microsoft." DirectML is only loaded when karaoke runs on a graphics card; the
  download dialog says so.

## ONNX Runtime WebGPU execution provider (Linux)

- The package `onnxruntime-ep-webgpu` 0.5.0 (the same binary as NuGet `Microsoft.ML.OnnxRuntime.EP.WebGpu` 0.5.0), MIT license, downloaded on the user's computer from files.pythonhosted.org with a pinned size and SHA-256, unmodified.
- Loaded only when karaoke runs on the graphics card.

## Microsoft Visual C++ Redistributable (Windows)

- Limusic ships four Microsoft Visual C++ runtime DLLs in the Windows installer, in the `vcruntime` folder next to the app: vcruntime140.dll, vcruntime140_1.dll, msvcp140.dll and msvcp140_1.dll (under 1 MB in total, version 14.44 or newer), unmodified, copied from the Visual Studio redistributable folder that Microsoft's licence terms allow applications to redistribute. `onnxruntime.dll` needs them. They are only loaded when karaoke is turned on; the loader refuses a copy older than 14.44, and if the folder is missing it uses the system's copy instead (the Microsoft Visual C++ Redistributable 14.44 or newer), showing a message with Microsoft's download link when that is missing or older.

## rclone 1.76.0 (music in OneDrive and Dropbox)

- © Nick Craig-Wood and the rclone authors, MIT License. Not part of the app: the official build is
  downloaded from [rclone.org](https://rclone.org) the first time the user connects a cloud, checked
  against a pinned SHA-256 (`src-tauri/src/cloud/rclone.rs`), and run unmodified as a separate program.

## SongMirror (reading an Amazon Music library)

- `src-tauri/src/sources/amazon.rs` is adapted from the read side of
  [ahnafnafee/songmirror](https://github.com/ahnafnafee/songmirror). Copyright (c) 2026 Ahnaf An Nafee,
  MIT License; the full text is at the top of that file.

## Home: "Top Picks for You" (all platforms)

- The choice of cards, the moods by hour of day, the emblems and the mood station follow Aura Hi-Res for Android, which adapted them from BitChord (kushagrasinghx/bitchord, commit 06b6585, GPL-3.0) and Levyra-deepsound (LUC4N3X/Levyra-deepsound, commit 704cef8, GPL-3.0-only). Rewritten here in TypeScript and Svelte under this repository's GPL-3.0 license (`ui/src/lib/toppicks.ts`, `ui/src/lib/components/MoodArt.svelte`, `ui/src/lib/components/TopPickCard.svelte`).

## LAME (saving songs as MP3)

- [LAME](https://lame.sourceforge.io/) by the LAME developers, GNU Library General Public License
  version 2 or later. Compiled from unmodified source into the app through the
  [`mp3lame-sys`](https://crates.io/crates/mp3lame-sys) crate (LGPL-3.0), whose package holds that source and its
  licence text (`COPYING`).

## AI artist list (`src-tauri/assets/ai_artists.txt`)

YouTube channel ids of artists that publish AI-generated music, copied unmodified from Aura Hi-Res for
Android, which compiled it from three public lists (ids only, filtered and merged; no names are shipped)
and from what YouTube itself marks as AI on each artist's page:

- [Soul Over AI](https://souloverai.com) ([xoundbyte/soul-over-ai](https://github.com/xoundbyte/soul-over-ai)),
  data provided by Soul Over AI, [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
- [mankidev/aimusic-blocklist](https://github.com/mankidev/aimusic-blocklist), Copyright (c) 2026
  mankidev, MIT.
- [CennoxX/spotify-ai-blocker](https://github.com/CennoxX/spotify-ai-blocker), Copyright (c) 2026
  CennoxX, MIT. It includes entries of [loved.music](https://loved.music) (CC BY 4.0) and of
  eye-wave/spotify-ai-blocklist (GPL-3.0).

## libmpv and FFmpeg (playing music)

- [mpv](https://mpv.io) (GPL-2.0-or-later in these builds) with [FFmpeg](https://ffmpeg.org) and the
  libraries they are built with, unmodified, each under its own GPL-compatible license.
- Windows installer: `libmpv-2.dll` from shinchiro's 2026-06-10 build, mpv v0.41.0-744 at commit
  [304426c39](https://github.com/mpv-player/mpv/commit/304426c39). Its build scripts, which name the source
  of every library in it, are at
  [mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake).
- AppImage: the packages of Ubuntu 24.04, whose source is at
  [packages.ubuntu.com](https://packages.ubuntu.com/source/noble/mpv). The deb and the rpm carry no copy: they
  use the system's.

## DJ mix (Settings → Playback → DJ transition)

- The filter sweep follows `CrossfadeDjSweep.kt` from Aura for Android, adapted from
  [maxrave-dev/core](https://github.com/maxrave-dev/core) (GPL-3.0).
- The room of the reverb exit uses the tunings of Freeverb by Jezar at Dreampoint (public domain).

## Beat This! (hearing the beat of a song for the DJ mix)

- `crates/player/assets/beat-this-small.onnx`: the small model (`small0`) of
  [Beat This!](https://github.com/CPJKU/beat_this) by Francesco Foscarin, Jan Schlüter and Gerhard
  Widmer, converted to ONNX for 15 seconds of music at a time. Code and published weights: MIT License,
  Copyright (c) 2024 Institute of Computational Perception, JKU Linz, Austria. Its text:

  > Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
  > associated documentation files (the "Software"), to deal in the Software without restriction,
  > including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense,
  > and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so,
  > subject to the following conditions: The above copyright notice and this permission notice shall be
  > included in all copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED "AS IS",
  > WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
  > MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS
  > OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF
  > CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
  > OTHER DEALINGS IN THE SOFTWARE.

- It runs on the user's computer, over [tract](https://github.com/sonos/tract) (MIT OR Apache-2.0).

## EfficientAT (hearing whether a song is tropical music for the DJ mix)

- `crates/player/assets/efficientat-latin.onnx`: the model `mn05_as` of
  [EfficientAT](https://github.com/fschmid56/EfficientAT) (weights from its release `v0.0.1`,
  `mn05_as_mAP_443.pt`), converted to ONNX for 10 seconds of music at a time with 16-bit weights. Of its
  527 outputs only «Salsa music» and «Music of Latin America» are kept. The model was trained on
  AudioSet (Google). Code and weights: MIT License, Copyright (c) 2022 Florian Schmid. Its text is the
  one above. It runs on the user's computer, over tract.
