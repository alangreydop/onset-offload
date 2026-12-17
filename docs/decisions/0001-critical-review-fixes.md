# Critical fixes from the December 2026 review

## Goal

Undo never deletes another card, and no check says "verified" about files it did not read.

## Requirements

1. Undo deletes only files of the roll its own job declared. It refuses when the job never declared a roll, when the copy finished, or when a later copy used the same roll.
2. `release-verify` re-hashes every roll that `release-check` lists, whatever its name or date folder. Nothing re-hashed is a failure.
3. The window only offers to release a card after a job that really copied it. `release-verify` with `--source` reads the card and requires every file, with the same MD5, in every destination. A checklist item marked `FAIL` blocks.
4. The MHL covers hidden files that the copy includes.
5. A folder that cannot be listed safely is an error, never an empty list.

## Constraints

- Never write to the card. Never overwrite footage.
- When in doubt, undo keeps the file.
- Undo snapshots from earlier versions stay readable, but they cannot say which roll was theirs, so undo refuses them.

## What can still go wrong

- A later copy into the same roll that was itself stopped leaves no manifest. Undoing the older job may delete files that the second one reused. Neither copy finished, so the card is still the original.
- If a copy breaks off with an error right after writing its manifest, undo refuses and blames a later copy. Nothing is deleted, but the message is misleading.
- MHL files made before 0.1.1 do not list hidden files, so such rolls now fail until a new MHL is made.

## Tried and rejected

- Comparing the card with its copies by name and size: cameras repeat clip names, and two clips can have the same size.
- Only shortening the 60-second margin: a retry skips files that are already there, so they keep their old time and undo would still delete them.
- Guessing the roll from the command line: it can be `auto`, and only the engine knows the result.
