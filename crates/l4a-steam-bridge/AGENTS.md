# l4a-steam-bridge

- Steamworks cdylib loaded by `l4a-core` (`steam/bridge.rs`) through a JSON C ABI: `l4a_steam_bridge_init`, `l4a_steam_bridge_request_json`, `l4a_steam_bridge_free_string`.
- Keep export names and JSON shapes in sync with `l4a-core`; never let panics cross the FFI boundary.
- Not a default member: `cargo check -p l4a-steam-bridge`. SDK notes: [steamworks-sdk-details.md](../../docs/guides/steamworks-sdk-details.md).
