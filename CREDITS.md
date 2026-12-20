# Credits

- Built as a companion part of the Lobotomy stack; Hermes Agent and the Hermes plugin manifest
  conventions are separate upstream projects.
- Log-format knowledge (Python logging blocks, systemd journal prefixes, tracing lines, Rust
  panic blocks) follows the formats emitted by Hermes Agent and Rust `tracing`/std panic hooks.
- The plugin shape (thin Python wrapper around a Rust binary, FastAPI `plugin_api.py`, manifest
  auto block) mirrors the conventions of the other Lobotomy stack parts (e.g. token-spend-rs,
  hermes-port-rs) by the same stack authors.
- Licensing: MIT OR Apache-2.0.
