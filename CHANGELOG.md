# Changelog

## 0.1.0 (unreleased)

First public version.

- New copy engine: one read of the card, up to two destinations, XXH64, MD5 and SHA-1 in the same pass, and resume after an interruption.
- Stop a copy and undo only what it wrote.
- Camera reports, Resolve and Avid metadata, AMF, FCP7 XML for sync, proxies and local transcripts.
- Camera names come from the project.
- Desktop window in Spanish and English.

Checked on macOS with generated clips on three separate volumes: both copies matched the card, one changed byte was reported, and a copy killed at 1 GB of 3 GB resumed and matched.
