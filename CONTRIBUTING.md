# Contributing

- Rust only for logic (clap, serde, chrono are the dependencies). Python exists only as glue in
  the OG Hermes plugin; keep it thin and argument-validated.
- Run before a PR:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
python3 -m unittest discover -s tests -p 'test_plugin.py' -v
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps
```
- Tests must not require a real model, network or live store: use fixtures and the fake runner
  shim (`ERRFIX_RUNNER`).
- New collectors need a fixture-based parser test; new fast paths need a detection test and an
  apply test on a temp config, plus an entry in the `fastpath::CATALOG`.
- Never commit a home path, secret, token or personal detail. Keep `--offline` deterministic.
- License: MIT OR Apache-2.0; contributions are accepted under the same dual licence.
