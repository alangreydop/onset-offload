# Changelog

## 0.1.8

- [Download the free, signed and notarized macOS installer](https://github.com/alangreydop/onset-offload/releases/tag/v0.1.8) for Apple Silicon. The speech model is optional.
- Move resume verification buffers off the stack. On Windows, preserve existing evidence and completed files, recover locks from exited processes and encode media paths correctly in sync XML.

- Read ahead one block on large files and reuse buffers. Process up to four independent clips or twelve small files in each batch.
- Verify rolls on both destinations in parallel. Check the entire card inventory against the recorded names before hashing so an incomplete roll can be rejected immediately. A successful match still requires every digest on every drive.

## 0.1.7

- Copy up to three independent clips concurrently and verify large destination files in parallel. Keep ordered manifests and full XXH64, MD5 and SHA-1 checks.
- Build the intake ASC MHL from the current verified source hashes and independently re-read each destination. Standalone MHL creation still hashes the files on disk.

## 0.1.6

- Follow the original media to both destinations in a compact, connected layout. Narrow windows and high zoom retain the stacked view when space is limited.

## 0.1.5

- Compare the original and both copies in aligned rows. Click a row or drag a connected drive onto it.
- Review the day and copy options together. Select an option by its label or switch.

## 0.1.4

- Review camera, roll and destination drives beside the offload button. During a copy the footer follows the running job, with its current file and one overall progress indicator.
- Verification errors name the affected clip and show recovery steps. The log retains the original checksum details.

## 0.1.3

- Select a source and a destination directly in the board. The next required slot is highlighted and a second copy remains optional.
- The headline and the offload button now agree when a drive cannot be identified. Preferences are grouped below offload options.

## 0.1.2

- The desktop app and the CLI use the same local copy and verification engine. The model-download feature enables optional speech model downloads.
- The workspace keeps transfer speed, time remaining and Stop visible at high zoom. Connected drives wrap before the day panel.
- Empty slots announce their unassigned state. The app distinguishes verified copies from release approval.

Safety fixes:

- **An offload could write on the card.** With `CARD/DCIM` as the source and `CARD` as the destination, it copied into the card. A destination on the card is now refused before anything is written.
- **A copy that failed its check kept its final name.** A file now gets its name only after it has been read back and matches. With `--overwrite`, the old file stays until then.
- **A disk that filled up in the middle of a file blocked the next tries.** They now work once there is space.
- **`offload verify` passed a file that `--verify-source` had found unstable.** Such a file no longer gets a checksum.
- **Two queued jobs could run at once** while the end-of-job notice was being sent.
- **Names with accents on HFS+ and exFAT disks** made a good copy look incomplete.
- **Interrupted copies could not resume on exFAT disks.**
- `--unit`, `--day`, `--roll` and similar values with `../` are refused. They could write outside the day's folder.
- The webhook only accepts web addresses. Other values could make `curl` read or write local files.
- A failed copy now names the first file that failed and why. Before, it only gave the number of failures.

Window:

- Releasing a card and undoing an ingest now need the button held for 1.2 seconds, with the mouse or with Space or Enter. Before, releasing took a single click.
- The ingest button becomes the progress bar while a card is copied. It turns green only when the copy is verified. Queueing the next card has its own button beside it.
- Switches and segmented controls move between states instead of jumping.
- **In English, a failed ingest looked ready to go.** The window told a failure from its Spanish words. It now keeps the result itself, in any language.
- **A failure disappeared from the screen** after "Keep what was copied", or after changing a setting. It now stays until the card is copied, undone or replaced. If another card starts from the queue, the failed one is still named.
- The reason for a failure, and what to do about it, are shown under the ingest button. Before, the advice was always to reconnect the destination.
- Stop, speed, time left and the current file are next to the progress bar, on the first screen.
- A copy to one disk no longer says it was verified on two.
- Coloured text can be read on the light theme, and no text is smaller than 12 points.
- The plan no longer asks for disks that are already assigned.
- The "Force (ignore warnings)" switch is now "Redo reports and proxies", which is what it does.

## 0.1.1 (2026-12-17)

Safety fixes. **Update if you built 0.1.0.**

- **Undo could delete another card.** It removed every new file of the day, including a card copied right after the stopped one. It now removes only the files of the roll that job declared. It refuses if that is not recorded, or if another copy used the same roll later. Jobs stopped in 0.1.0 can no longer be undone.
- **`release-verify` could pass without reading every roll.** It skipped rolls with unusual names and rolls in the folder of the day before midnight. It now reads every roll that `release-check` lists, and fails if it finds none.
- **The window could offer to release a card that was never copied**, when the verified copy was switched off. A full verification now reads the card too and compares it with every copy. A checklist item marked `FAIL` blocks the release.
- **Hidden camera files were missing from the MHL.** They are now listed and checked.
- **A folder that could not be read safely counted as empty.** It is now an error.
- Ingest manifests now carry the roll in their name: `ingest_manifest_<camera>_<roll>_<time>.csv`.

Rolls that contain hidden files and were sealed with 0.1.0 will now fail the check, because their MHL does not list those files. Check the roll with `offload verify` first, then make its MHL again with `onset-offload ascmhl create --force --roll-dir <folder> --roll <name>`.

## 0.1.0

First public version.

- New copy engine: one read of the card, up to two destinations, XXH64, MD5 and SHA-1 in the same pass, and resume after an interruption.
- Stop a copy and undo only what it wrote.
- Camera reports, Resolve and Avid metadata, AMF, FCP7 XML for sync, proxies and local transcripts.
- Camera names come from the project.
- Desktop window in Spanish and English.

Checked on macOS with generated clips on three separate volumes: both copies matched the card, one changed byte was reported, and a copy killed at 1 GB of 3 GB resumed and matched.
