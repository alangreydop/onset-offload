# What the window says about an ingest

## Goal

At a glance, and in any language, the operator knows whether a card is safe, what went wrong if it is not, and what to do next.

## Requirements

1. The result of an ingest is kept as a value (`IngestOutcome`), never read back from the text on screen.
2. A failed or stopped ingest stays on screen until the card is copied, the ingest is undone, or the card or the session is changed. No other message hides it.
3. If the queue moves on to another card, the failed one is still named until the operator dismisses it.
4. The reason is the engine's own error. Advice is given only for an error we recognise, and only from the error itself, not from the rest of the log.
5. Stop, speed, time left and the reason for a failure are on the first screen at 1440×900 and at 1024×700.
6. Text has a contrast of at least 4.5:1 in both themes and is at least 12 points. The logo is the exception.

## Constraints

- The release gate does not change. These states never open it.
- Green, orange, red and blue keep their system values as fills. Text uses a darker or lighter shade of each (`ink`).
- The text written in manifests does not change.

## Decisions

- **`force` stays on by default, with another name.** It does not ignore warnings about the copy. It makes again the reports and proxies that already exist, and without it a second ingest of the same card stops at the report. It never overwrites footage. The old name said something else, so the name is what changed.
- **A job that can no longer be found counts as failed.** Its result is unknown, and unknown is not good.

## Tried and rejected

- Adding the English words to the old text search: the next message or language would break it again.
- Giving advice from the whole log: the log starts with the command, so `--source` and a folder name were enough to choose the wrong advice.
- Testing the advice with invented errors only: real failed copies just said how many files had failed. The engine now gives the first cause too.
