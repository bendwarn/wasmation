# Contributing to wasmation

[Traditional Chinese](CONTRIBUTING.md)

## Local development

Check the README's [installation requirements](README.en.md#installation) first. Run the following commands from the repository root.

```sh
rustup target add wasm32-wasip2
cargo build --locked --bins
```

To use a development build with live windows, install the service, register the development binary, and complete the [macOS permissions setup](README.en.md#macos-permissions).

```sh
cargo run --locked -- service install
cargo run --locked -- permissions templates/script/src/script.rs --preview
```

## Tests and checks

```sh
cargo test --locked
cargo clippy --locked --all-targets --features dev-tools -- -D warnings
```

Rustdoc and the Rust-to-WASM integration tests share the same [script examples](docs/examples/). The integration tests use Wasmtime to check the window criteria, anchor text, and actions that each component returns. They verify planning and dispatch with a recorder.

`cargo clippy` checks the CLI, background service, WASM runtime code, and shared script methods. The following command uses `wasm32-wasip2` by default to check compilation and export bindings for the template on the target used by scripts.

```sh
cargo dev template clippy -- -D warnings
```

You can also verify a script preview with a local screenshot. Replace `my_script.rs` and `screenshot.png` with your file paths.

```sh
cargo run --locked -- preview my_script.rs --image screenshot.png
```

### Acceptance testing with an existing window

Capture a screenshot of a window that is already open and use it to create an anchor test case. To verify anchoring, compare the planned pixel coordinates with the target in the screenshot. To verify dispatch, inspect the visual or accessibility state of the same window after the action. Undo the action if needed.

### Two-window dispatch test

This test opens dedicated test windows to verify background dispatch and foreground focus in a logged-in macOS desktop session. The foreground test window needs permission to send keyboard events. The results apply to the macOS version, driver, and test app used for the run.

```sh
cargo dev parallel-test --isolated-session
```

## Repository layout

- [`src`](src/) contains the CLI, local background service, WASM execution and planning code, and `cargo dev` commands.
- [`templates/script`](templates/script/) is the template the CLI embeds to compile scripts. It contains the script API, examples, and WIT definitions.
- [`tests/fixtures`](tests/fixtures/) contains the window app used for desktop tests on macOS.

See the [architecture document](docs/architecture.en.md) for component responsibilities and the local service protocol.
