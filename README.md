<div align="center">

# velio.

**A free, open-source local media asset management (MAM) desktop app for Windows — find and reuse the images, videos and audio on your PC, USB drives and NAS**

[Website](https://laypauls.github.io/) · [Download](https://github.com/laypauls/velio-mam-desktop/releases/latest) · [FAQ](#faq)

![Release](https://img.shields.io/github/v/release/laypauls/velio-mam-desktop)
![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6)
![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB)
![Rust](https://img.shields.io/badge/Rust-stable-000000)
![License](https://img.shields.io/badge/license-GPL--3.0--only-blue)

[한국어](README.ko.md) | **English**

</div>

![velio. gallery screen](docs/images/preview.png)

---

## About

velio. is a free, open-source **media asset management (MAM)** desktop application for a single user on Windows 10/11.
It automatically registers, organizes and indexes the images, videos and audio files you own, scattered across local drives,
external USB drives and NAS shares, and helps you reuse your media library through fast search, previews, copying and export.

- **Originals stay untouched**: files are indexed where they are. The app never modifies, moves or deletes originals on its own.
- **Offline first**: library management and search work without an internet connection. The network is only used for external AI analysis and the first download of local AI models.
- **Built for large libraries**: designed to show the first page of search results within 3 seconds for a library of 1 million media files.

> [!NOTE]
> velio. is in **early development (0.x)**. The installer is not code-signed (expect a SmartScreen warning), and features and data formats may change.

## Download

1. Download `velio_<version>_x64-setup.exe` from the [latest release](https://github.com/laypauls/velio-mam-desktop/releases/latest).
2. Run it. It installs for the current user, no administrator rights needed.
3. Windows SmartScreen may warn about an unrecognized app because the installer is not code-signed. Choose **More info → Run anyway**.

- **Requirements**: Windows 10 or 11 (x64), WebView2 Runtime (included in Windows 11)
- **Updates**: the app checks for new versions and installs one only after you approve it. A failed update rolls back to the previous version automatically.
- **Your data**: the database, indexes and thumbnails are stored in `%LOCALAPPDATA%\MAMDesktop\MAMData` (see [Data location](#data-location)).

## Use cases

- **Video editors and creators**: find footage, B-roll and audio across project drives by file name, tag, scene description or spoken words.
- **Photographers**: search years of RAW and JPEG archives by date, camera metadata, keywords or a natural-language description.
- **NAS media libraries**: index photos and videos on a NAS share and keep browsing thumbnails and search results while it is offline.
- **Personal archives**: tag, rate and collect family videos, voice memos and screenshots without moving files out of their folders.

## Features

### Media ingestion and management
- Register multiple managed folders (including subfolders) on local drives, external USB drives and NAS shares
- Real-time change detection plus periodic rescans; interrupted scans resume where they left off
- Identity based on immutable asset IDs: a file that only changed path is relinked to its existing asset, and a file whose content changed becomes a new asset
- **Exact duplicates** are detected by full-content hash
- Disconnected drives or NAS shares are not treated as deletions. Assets are marked `offline` or `missing`, and their thumbnails, search data and AI results are kept
- Metadata extraction (capture date, resolution, duration, etc.), thumbnails and video previews

### Browsing and search
- Folder browser, virtualized gallery, list view, grouping and sorting by date
- **Full-text search** over file names, tags, notes and metadata (with Korean morphological analysis), combined with filters for type, date, duration, size and more
- **Natural-language semantic search** and similar image/video search (local embedding models)
- Custom metadata fields (short text, number, date, yes/no, single and multiple choice) usable as gallery filters, never written to the original files

### Organizing and reuse
- Tags, notes, favorites, star ratings and virtual collections (an asset can belong to several collections without moving files)
- Bulk copy and export of multiple selected items, copy files to the clipboard
- Open the original, or reveal its location in Windows Explorer

### Preview and playback
- Image viewer and built-in video/audio player (libmpv worker process) that handles professional codecs
- External subtitles, scene-cut detection and editing, play ranges and resume playback

### AI analysis
- **External AI**: official OpenAI, Gemini and Claude APIs (Claude also works with a subscription account through a Claude Code CLI the user has installed and signed in to)
- Image descriptions, scene descriptions from representative video frames, OCR and keyword generation. Results can be edited and are automatically reflected in search
- **Local AI**: CLIP and multilingual-e5 embeddings (ONNX Runtime) and whisper.cpp speech-to-text (STT)
- Nothing is sent externally until the user gives consent once. Transfers are limited to downscaled images, representative frames and metadata/text. Original audio is never sent out; only local STT is used
- Automatic retries, manual retry of failed jobs, per-file success/failure history, usage logging, pause and resume

### Protection and operations
- Originals are deleted or moved only on an explicit user request, after **password authentication**
- Automatic and manual DB backups (configurable interval, retention count and location), restore, and a reset of MAM-managed data (originals excluded)
- Folder watching while running in the system tray; approval-based automatic updates with automatic rollback to the previous version on failure
- Extensible **plugins**: JavaScript plugins running in a QuickJS sandbox add metadata, analysis and export features
- Multilingual UI: English and Korean built in; Japanese, Spanish, French and German language packs included

## Supported formats

| Type | Formats |
|---|---|
| Image | JPG/JPEG, PNG, GIF, WebP, BMP, TIFF, HEIC/HEIF, AVIF, RAW (CR2, NEF, ARW, DNG, etc.) |
| Video | MP4, MOV, AVI, MKV, WMV, WebM, MPEG/MPG, MTS/M2TS, MXF, etc. |
| Audio | MP3, WAV, AAC/M4A, FLAC, OGG/Opus, WMA, AIFF |

> Supported extensions do not guarantee decoding, thumbnails or playback. These depend on the codec and installed system codecs (e.g. the HEIF extension). Document files are not managed.

## Tech stack

| Area | Components |
|---|---|
| App shell | [Tauri 2](https://tauri.app/) (WebView2) |
| UI | React 19 · TypeScript · Vite · Tailwind CSS v4 · shadcn/ui · TanStack Query/Virtual · i18next |
| Core | Rust: file identity and watching, job queue, search coordination |
| Source-of-truth DB | SQLite (WAL, rusqlite + refinery migrations) |
| Full-text | Tantivy + Lindera (ko-dic) |
| Vector search | Exhaustive (flat) scan · f16 · mmap |
| Media | FFmpeg/FFprobe (LGPL build) sidecars, `image`, libmpv |
| AI | ONNX Runtime (`ort`), whisper.cpp sidecar, official external AI APIs |
| Plugins | QuickJS-NG worker process |

SQLite is the only source of truth. The Tantivy and vector indexes are derived data that can always be rebuilt from SQLite and the stored embeddings.
Index synchronization uses a Transactional Outbox with revisions.

## Repository layout

```text
velio-mam-desktop/
├─ src/                    React UI (components, state, i18n, IPC wrappers)
├─ src-tauri/              Tauri app: commands, startup and update guard, installer config
├─ crates/
│  ├─ mam-db               SQLite layer · migrations · settings · backup
│  ├─ mam-core             asset identity and file state, scan/watch/job queue, user data, original protection
│  ├─ mam-search           Tantivy full-text · Outbox index worker · search coordinator
│  ├─ mam-vector           vector index · embedding store
│  ├─ mam-media            format detection · FFmpeg/FFprobe · metadata · thumbnails
│  ├─ mam-ai               model download · ONNX embeddings · STT · external AI adapters
│  ├─ mam-player(-worker)  player host + libmpv worker process
│  └─ mam-plugin-*         plugin manifest, host, worker, gateway and runtime
├─ examples/plugins/       sample plugin and plugin API type definitions
└─ scripts/                sidecar download, worker builds, license generation, performance measurement
```

## Building from source

### Prerequisites

- Windows 10/11 (x64), WebView2 Runtime
- [Node.js](https://nodejs.org/) 24.x, [pnpm](https://pnpm.io/) 10.x
- [Rust](https://www.rust-lang.org/) stable (`x86_64-pc-windows-msvc`)
- Visual Studio 2022 Build Tools with "Desktop development with C++"

> The first build needs network access (it downloads a Korean dictionary of about 48 MB and the ONNX Runtime static library of about 360 MB).

### Build and run

```bash
pnpm install                     # install dependencies
cargo build --workspace          # full build including player and plugin workers (once)
pnpm tauri dev                   # run in development mode
pnpm dev:temp                    # run in development mode with a synthetic test library
```

To use the built-in player and media processing, fetch the sidecars (FFmpeg, whisper.cpp, libmpv). Binaries are not committed to the repository.

```powershell
./scripts/fetch-sidecars.ps1     # download + SHA-256 verification + placement
```

### Tests

```bash
pnpm typecheck                   # TypeScript check
pnpm test                        # frontend tests (vitest)
cargo test --workspace           # Rust unit and integration tests
cargo clippy --workspace --all-targets -- -D warnings
```

### Building the installer

```bash
pnpm tauri build --config src-tauri/tauri.sidecars.conf.json
```

This builds an NSIS installer and requires an updater signing key. See **[DEVELOPER.md](DEVELOPER.md)** (Korean) for the data directory layout, writing migrations, the release and update process, and per-feature development notes.

## Data location

Managed data (DB, search indexes, thumbnail cache, AI models, backups, logs) is stored in `%LOCALAPPDATA%\MAMDesktop\MAMData` by default, and the location can be changed in Settings.
Nothing is written to your original media folders, and managed data is kept when the app is uninstalled.

## Plugins

A plugin consists of a `plugin.json` manifest and a single JavaScript file, and runs in a separate worker process with no network, file or process access.
It can only use the permissions it declares and the user grants (read metadata, read thumbnails, KV storage, add tags, export). No API can modify original media.

- Sample: [`examples/plugins/exif-summary/`](examples/plugins/exif-summary/)
- Type definitions: [`examples/plugins/plugin-api.d.ts`](examples/plugins/plugin-api.d.ts)
- Install: in the app, **Settings > Plugins > Install from folder…**

## FAQ

**Is velio. free?**
Yes. velio. is open-source software under the GPL-3.0-only license, with no paid tier. If you choose to use an external AI service (OpenAI, Gemini or Claude), that provider bills you for your own API key or subscription.

**Does velio. modify, move or copy my files?**
No. velio. indexes files where they are and never copies them into its own library. It writes thumbnails, indexes and backups only to its own data folder. Originals are deleted or moved only when you explicitly ask for it and confirm with your password.

**Does it work offline?**
Yes. Browsing, full-text search, semantic search, local speech-to-text and organizing all work without an internet connection. The network is used only for external AI analysis (if you enable it), the first download of local AI models and update checks.

**Does it upload my media to the cloud?**
Not unless you turn on external AI analysis and give consent. Even then, only downscaled images, representative video frames and metadata or text are sent. Original files and original audio are never uploaded; speech-to-text runs locally.

**What happens when an external drive or NAS is disconnected?**
Its assets are marked `offline` rather than deleted. Thumbnails, tags, search data and AI results are kept, and the assets come back when the drive is reconnected.

**Can I search with natural language?**
Yes. Local embedding models (CLIP and multilingual-e5) let you search images and video frames by a description such as "a red car on a beach at sunset", and find visually similar images and videos.

**How large a library can it handle?**
velio. is designed for libraries of up to 1 million media files, with a target of showing the first page of search results within 3 seconds.

**Does it run on macOS or Linux?**
Not at the moment. velio. supports Windows 10 and 11 (x64) only.

**What is the difference between MAM and DAM?**
Both manage digital media. Media asset management (MAM) usually refers to time-based media such as video and audio, while digital asset management (DAM) usually focuses on images and documents. velio. manages images, video and audio, but not documents.

## License

This project is distributed under the [GNU General Public License v3.0 only](LICENSE) (GPL-3.0-only), with an additional permission for plugins: plugins that interact with the app only through the plugin API may use any license (see [LICENSE](LICENSE)).

Notices for the third-party programs bundled with the installer (FFmpeg, whisper.cpp, libmpv), libraries and AI models are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
Some components, such as the bundled FFmpeg build, are under their own licenses, such as the LGPL; see the notices above.
