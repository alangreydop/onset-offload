# Instructions for coding agents

Onset Offload copies camera cards. A mistake here can destroy footage that cannot be shot again.

## Map

- `src/engine/`: reads the source once, hashes it and writes every destination
- `src/offload.rs`: one card into one or two drives, including resume
- `src/workflow.rs`: the whole job for a card, and the release checks
- `src/undo.rs`: removes only what a stopped copy created; the engine declares which roll is its own
- `src/gui/`: desktop window; its decisions live in `src/gui_model.rs`
- `src/strings.rs`: all text on screen, in Spanish and English

## Rules

- Never write to the source, and never add a command that formats or erases a card.
- Never overwrite or delete a partial file to make a test pass.
- An unreadable or unknown file is an error to report, not a file to skip.
- Write a failing test before a fix.
- No real names of productions, clients or people.

## Checks

```bash
cargo fmt --check
cargo clippy --all-targets --features gui -- -D warnings
cargo test --features gui
```
