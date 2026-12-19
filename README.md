![Onset Offload: know the copy is good before you format the card](docs/images/hero.png)

**English** · [Español](README.es.md)

# Onset Offload

[**Download Onset Offload 0.1.8 for Mac**](https://github.com/alangreydop/onset-offload/releases/download/v0.1.8/Onset-Offload-0.1.8.dmg) · Apple Silicon · macOS 12 or later · [SHA-256 and release notes](https://github.com/alangreydop/onset-offload/releases/tag/v0.1.8)

**Onset Offload is made for audiovisual professionals.** It exists to make the DIT's job better, on productions of any size, so that everyone on set can hand over a card safely and with peace of mind.

Until somebody copies it, the camera card is the only copy of the day's work. Onset Offload copies it to two drives, checks that both copies match the card, and leaves the paperwork the edit needs.

It is a desktop app and a command line tool, written in Rust. It needs no account, and it works offline. Speech model downloads and notification webhooks are optional. It is free under the Apache 2.0 license.

[Install](#install) · [Use it](#use-it) · [What it checks](#what-it-checks) · [Project status](#project-status) · [Contribute](CONTRIBUTING.md)

> [!WARNING]
> **If you built Onset Offload before version 0.1.1 (17 December 2026), update before you use it again.** In those builds, **Undo** could delete a different card that was copied to the same day, right after the one you stopped. The final checks could also pass for files they had not read. Both are fixed in 0.1.1: see the [changelog](CHANGELOG.md). If you have already formatted a card after using Undo, check that its files are still on both drives.

## Who it is for

- **DITs and data wranglers** who answer for the footage and need proof that every copy is good.
- **Camera assistants and small crews** where one person shoots, copies and delivers.
- **Local production companies** that want the same care as a large shoot without a large budget.
- **Larger productions** that need the same folders, checksums and reports from every camera, every day.

A two-person documentary and a series with several cameras have the same problem: once a card is formatted, only the copies are left. The app should make that moment calm, whatever the budget.

## What you get from one card

| | |
|---|---|
| **Two verified copies** | The card is read once and written to both drives at the same time. |
| **Checksums** | XXH64, MD5 and SHA-1 for every file, plus an MD5 hashlist in ASC MHL format. |
| **A camera report** | HTML and PDF, with three stills per clip, timecode, codec, resolution and audio. |
| **Files for the edit** | CSV and ALE metadata for Resolve and Avid, ACES AMF files, and an FCP7 XML for syncing the day. |
| **Proxies** | Editorial ProRes or review H.264, with an optional LUT and burn-ins. |
| **Sound transcripts** | On your Mac with Whisper and a local speech model. |

![Camera report made from four generated test clips](docs/images/report.png)

## What it checks

- **A failed drive does not stop the other one.** Each destination is written and checked separately.
- **An interrupted copy continues.** Progress is saved only once every drive has written that far. If the saved part does not match, the copy stops and asks you, instead of guessing.
- **A half-written file never looks finished.** It keeps a `.onsetpart` name until it is complete.
- **Two folders on one volume are not a backup.** The final check refuses them. It cannot tell when two volumes share one physical disk, so use two disks.
- **The software never clears a card.** It has no command to format or erase one. A person signs the release checklist.

## Install

Open the DMG and drag **Onset-Offload** to **Applications**. The app is signed with Developer ID and notarized by Apple. It includes FFmpeg, FFprobe, Whisper and ncc-cli.

For offline transcription, run this command once in Terminal while online. It downloads the optional speech model (1.62 GB) to your user account.

```bash
/Applications/Onset-Offload.app/Contents/MacOS/onset-offload workflow transcribe-sound --download-model large-v3-turbo
```

### Build from source

You need [Rust](https://rustup.rs) and [FFmpeg](https://ffmpeg.org).

```bash
git clone https://github.com/alangreydop/onset-offload.git
cd onset-offload
cargo build --release --features gui
```

## Use it

Open the app:

```bash
ONSET_LANG=en ./target/release/onset-offload app
```

1. Check the date, camera and roll in **Day**. In smaller windows, open the panel from the header.
2. Click **Original media** to choose the card, then **Primary copy** to choose the destination drive. For a second copy, assign another physical drive to **Safety copy**. You can also drag each device into place.
3. Confirm the camera, roll and destination drives in the footer. Review folders in **Copy plan**. Click **Offload and verify**. During an offload, **Stop** asks for confirmation.
4. If the offload fails, keep the card and open **See log**. Once verified, check the handoff requirements before holding the release control. Only the DIT can authorize formatting.

The same job from a terminal:

```bash
onset-offload workflow card-intake \
  --source /Volumes/CARD_A \
  --root /Volumes/SHUTTLE_SSD --root2 /Volumes/BACKUP_RAID \
  --date 2026-12-16 --episode-block EP101 --day Day01 --unit MU \
  --camera A_CAM --roll A_CAM_A001 \
  --copy-plan-b --asc-mhl --make-proxies --pdf
```

At the end of the day, read every file again on both drives:

```bash
onset-offload workflow release-verify \
  --root /Volumes/SHUTTLE_SSD --root2 /Volumes/BACKUP_RAID \
  --date 2026-12-16 --episode-block EP101 --day Day01 --unit MU
```

Add `--source /Volumes/CARD_A` to read the card as well, and check that everything on it is in both copies.

Camera names and folder names belong to your project. Run `onset-offload project init`, then edit the file it creates.

The app speaks Spanish and English. Spanish is the default, and some terminal messages are still only in Spanish.

## Project status

Version 0.1.8. Development started before this repository; the earlier history stays private because it names real productions. See the [changelog](CHANGELOG.md).

- The author uses the app on real shoots. **The copy engine was rewritten for this public release and has not been on a shoot yet.** Until it has, keep a second way of checking your copies.
- The installer is for Apple Silicon Macs. Windows and Linux passed automated tests. Their CI packages omit media helpers.
- Card detection knows the folder layouts of Sony, Canon, Panasonic, RED, ARRI, Blackmagic, DJI and GoPro. The tests use recreated layouts, not real cards.
- The ASC MHL file is a single hashlist. It does not keep the chain of generations, and it has not been checked against the official ASC tool.

## What comes next

1. Full ASC MHL history, checked against the official tool.
2. Full installers for Windows and Linux.
3. Real folder listings from more cameras. [You can help with this](CONTRIBUTING.md#send-a-card-layout) without writing code.
4. Every message in English.

## License

[Apache 2.0](LICENSE). The Outfit font uses the [SIL Open Font License](src/assets/fonts/Outfit-OFL.txt) and the Bootstrap icons use the [MIT License](assets/icons/bootstrap/LICENSE.md).

Made by [@alangreydop](https://github.com/alangreydop).
