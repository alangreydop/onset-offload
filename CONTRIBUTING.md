# Contributing

Issues and pull requests are welcome in English or Spanish. Puedes escribir en español.

## Send a card layout

You do not need to write code. Open an issue with the camera model, the recording format, and the list of files on the card:

```bash
cd /Volumes/YOUR_CARD && find . -type f | head -200
```

Send the list only, never the footage. Change any name that identifies a production or a person.

## Report a problem

Say what you did, what you expected, and what happened. Include the output of `onset-offload workflow doctor`. If a copy was wrong, keep the card and both copies as they are until somebody has looked at it.

## Change the code

Run the same checks as CI before you open a pull request:

```bash
cargo fmt --check
cargo clippy --all-targets --features gui -- -D warnings
cargo test --features gui
```

- A bug fix needs a test that fails without it.
- Changes to `src/engine`, `src/offload.rs` or `src/undo.rs` touch people's only copy of their footage. Explain what happens if the power goes out halfway.
- Never use real production names, people or footage in code, tests or screenshots.
