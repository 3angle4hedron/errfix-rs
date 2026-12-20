# Credits

Lobotomy Labs builds clean-room Rust + Rattle implementations. Third-party names are credited here only; they do not appear in repo names, descriptions, README or UI.

- **Hermes Agent** — by Nous Research (MIT). The original agent and gateway whose plugin manifest conventions, log formats and gateway layout this part interoperates with.
- **Claude Code** — by Anthropic. Reference for agent CLI behaviour and config formats.
- **Anthropic Messages API** — model provider supported by the stack.
- **OpenAI / GPT** — model providers supported by the stack; live-voice sign-in errors follow the OpenAI/ChatGPT log wording.
- **Omarchy** — desktop layout reference for `lobotomy-os`.

Log-format knowledge (Python logging blocks, systemd journal prefixes, tracing lines, Rust panic blocks) follows the formats emitted by Hermes Agent and Rust `tracing`/std panic hooks.

The plugin shape (thin Python wrapper around a Rust binary, FastAPI `plugin_api.py`, manifest auto block) mirrors the conventions of the other Lobotomy stack parts (e.g. token-spend-rs, port-rs) by the same stack authors.

## Crates

- [chrono](https://crates.io/crates/chrono) – thanks for the great crate
- [clap](https://crates.io/crates/clap) – thanks for the great crate
- [serde](https://crates.io/crates/serde) – thanks for the great crate
- [serde_json](https://crates.io/crates/serde_json) – thanks for the great crate
- [sha2](https://crates.io/crates/sha2) – thanks for the great crate

License: MIT OR Apache-2.0

Built by Lobotomy Labs
