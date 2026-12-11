# l4a-vpk

- Pure VPK read/write, KeyValues, addon metadata, Dummy VPK and addonlist planning.
- Tests build real VPKs with `write_vpk()` in temp dirs; no fixed binary fixtures.
- Dummy format changes must stay readable by `inspect_dummy_vpk` for older versions. Run `cargo test -p l4a-vpk`.
