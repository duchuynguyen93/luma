# Luma

Control external monitors from the Windows 11 tray over **DDC/CI**: brightness, contrast, input
source and power, plus refresh rate and HDR. A sunrise/sunset schedule, per-game presets and a
low-poly 3D view of your desk (which can be switched off) are planned; see `docs/plans/v1.md`
(Vietnamese).

Status: **M0** (foundation, probe, 3D spike). Nothing here is a usable app yet, and the Windows
parts have not been tried on real monitors.

Development happens on a Mac against a mock backend; Windows is type-checked there and built by CI.

## Layout

- `crates/core` pure model, priority engine, schedule and sun times, MCCS capabilities parser,
  throttle, JSON store, mock backend
- `crates/platform` Windows calls behind traits (`Displays`, `Processes`), tray, hotkey, autostart
- `crates/scene3d` 3D without a GPU pipeline: meshes, projection, culling, painter's ordering
- `crates/ui` GPUI theme and components
- `crates/app` the `luma` binary and `examples/scene_spike.rs`
- `crates/probe` `luma-probe`, a Windows CLI to verify the mechanisms on a real PC

## Probe

```
luma-probe list
luma-probe get <monitor> <vcp>
luma-probe set <monitor> <vcp> <value>
luma-probe sweep <monitor>
luma-probe refresh <monitor> <hz>
luma-probe hdr <monitor> on|off
luma-probe input <monitor> <hex>
luma-probe power <monitor> off
luma-probe selfcheck
```

`<monitor>` is the number shown by `list` or a part of the name. Every command also writes
`luma-probe-<date>-<time>-<ms>-<command>.txt` next to the exe (its path is the first line printed).

Turn DDC/CI on in the monitor's own menu if `list` says it has none.

## Build

Rust 1.99.1 (see `rust-toolchain.toml`).

```
cargo test --workspace
cargo run -p luma-app --example scene_spike
```

## License

MIT. Parts are copied from the author's other MIT projects (Soundlane, and through it Timbre and
Respawn); each copied file says where from. Third-party licenses (Inter, Lucide) are listed in
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
