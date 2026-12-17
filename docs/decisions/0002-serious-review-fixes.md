# Serious fixes from the December 2026 review

## Goal

The app writes only where it should, a failed copy never looks like a good one, and a failed try never blocks the next one.

## Requirements

1. No offload writes on the card. A destination on the card, or a source inside the destination, is refused before the first folder or speed probe. If the source is a folder inside a card (`CARD/DCIM`), the whole card is protected.
2. A write error in the middle of a file leaves nothing that stops the next try.
3. A file takes its final name only after it has been read back and matches the card. With `--overwrite`, the old file stays until then.
4. A file that `--verify-source` reads differently twice gets no checksum. It is a failed row in the manifest, and `offload verify` reports it.
5. One job runs at a time, also while the end-of-job notice is being sent, and after a job that could not start.
6. A name with accents is the same file on a disk where macOS stores them split (HFS+ and exFAT).
7. The day, the roll and the camera are folder names. A path, `.` or `..` is refused before any write.
8. The webhook is a web address and nothing else.

## Constraints

- Never write to the card. Never overwrite footage unless asked.
- Interrupted copies made by earlier versions still resume.
- File names are compared in one spelling, but never changed on disk.
- Copies to exFAT disks must keep working.

## What can still go wrong

- A card is recognised by its folders. For a source folder inside a card with an unknown structure, only that folder and what contains it are protected.
- exFAT has no rename that refuses to replace. There the name is checked first and then renamed. The roll's lock keeps other copies of this app out of that gap, but not other programs.
- A process killed while a file is being checked leaves a partial, as when it is killed while copying. If the file is under 32 MiB, the next try sets that partial aside and fails, and the one after works. This was already so.
- If a file was recorded by an earlier good offload and `--verify-source` now finds the card unstable, the earlier checksum stays. The copy on disk is still the one that matched then.

## Tried and rejected

- Publishing with the exclusive rename only: macOS answers "Operation not supported" on exFAT, so every copy to such a disk would have failed. Resuming on exFAT already failed for this reason.
- Setting aside a fresh copy that fails its check: the MHL of the next try would list it. The card still has the file and the manifest keeps both hashes, so it is deleted.
- Cleaning bad names instead of refusing them: the existing cleaning keeps dots, so `..` goes through it unchanged, and the day was joined to the path without any cleaning.
- Refusing an empty camera: the window sends none for sound.
- Sending the notice in the background without changing the queue: it shortens the gap between two jobs but does not close it.
