# l4a-logging

- Logging setup, daily-rolling log files (tracing-appender), and network/process audit helpers.
- Anything logged from URLs or command lines must go through `redact`.
- Behavior and redaction rules: [logging.md](../../docs/guides/logging.md). Run `cargo test -p l4a-logging`.
