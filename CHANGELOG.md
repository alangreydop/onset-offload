# Changelog

## Unreleased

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

Window:

- Releasing a card and undoing an ingest now need the button held for 1.2 seconds, with the mouse or with Space or Enter. Before, releasing took a single click.
- The ingest button becomes the progress bar while a card is copied. It turns green only when the copy is verified. Queueing the next card has its own button beside it.
- Switches and segmented controls move between states instead of jumping.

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
