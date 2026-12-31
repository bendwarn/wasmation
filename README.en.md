# In plain English

[Traditional Chinese](README.md)

CuaDriver accepts commands as JSON. This repository lets any program that compiles to WebAssembly drive CuaDriver without involving AI.

Render therefore unto Cesar the things which are Cesar's.

# wasmation

Use the CLI to compile, preview, and run WebAssembly automation scripts that send mouse actions, keystrokes, and text to a specific macOS window or set values in its controls.

## Installation

The CLI has been tested on Apple silicon Macs. Installing from source requires a Rust toolchain installed through rustup and the Xcode Command Line Tools (`xcode-select --install`). Run the following commands from the repository root.

Compiling `.rs` scripts requires the WASM target. You can skip this step if you only use precompiled `.wasm` components.

```sh
rustup target add wasm32-wasip2
```

### Install the CLI and background service

```sh
cargo install --path . --locked
rustomation service install
rustomation --help
```

Cargo installs the CLI and background service binaries. `rustomation service install` assembles the service app, signs it locally with an ad hoc signature by default, and registers the current CLI path.

### macOS permissions

Listing or previewing live windows requires Screen Recording permission. Running scripts against those windows also requires Accessibility permission. Install the official Cua Driver at `/Applications/CuaDriver.app`. Run `cua-driver permissions grant` to open the guided setup and grant both permissions to `CuaDriver.app`. [Cua Driver installation guide](https://cua.ai/docs/cua-driver/quickstart)

Use `cua-driver permissions status --json` to check the background service and system permissions. Use `rustomation permissions my_script.rs` to check the permissions a particular script needs.

Compiling scripts and previewing against local images require neither Cua Driver nor desktop permissions.

When checking permissions or working with live windows, Rustomation starts Cua Driver in the background as needed and waits for it to connect. Complete the macOS permissions setup on first use or after permissions are revoked.

## Usage

**`rustomation run` acts on live windows.** Preview the script first and check the target window and action order. The field that currently has focus in the target window receives keyboard input. Actions already sent cannot be undone by stopping the script.

### Using the CLI

This example uses the keyboard script included in the repository. Focus an empty text field in a test window, then replace `1234` with the `window_id` reported by Cua Driver.

```sh
cua-driver call list_windows '{"on_screen_only":true}'
rustomation preview templates/script/src/script.rs --window 1234
```

After checking the preview, run the script against the same test window. It types `Rustomation`. Press Ctrl+C to stop any remaining actions.

```sh
rustomation run templates/script/src/script.rs --window 1234
```

The CLI hides Cua's automation cursor and sends actions to the specified window. You can switch to the target window during a run. If you are using the keyboard or mouse, the script waits for a pause and checks the same window before it resumes. It stops if the visual anchor changes. Progress marked as dispatched means Cua sent the action. The window may look the same afterward.

| Task | Command |
| --- | --- |
| Preview against a local screenshot | `rustomation preview my_script.rs --image screenshot.png` |
| Compile a script to WASM | `rustomation build my_script.rs -o my_script.wasm` |
| Look up apps and bundle IDs | `cua-driver call list_apps` |
| List visible windows | `cua-driver call list_windows '{"on_screen_only":true}'` |
| Generate `target()` for a window | `rustomation windows --id 1234 --rust` |
| Check or stop a background job | `rustomation service status`, `rustomation service stop` |

Use `--json` for structured results, as in `rustomation preview my_script.wasm --window 1234 --json`. Use `--help` to see all options for a command.

### Writing Rust scripts

Start with the [keyboard example](templates/script/src/script.rs). Use `plan()` to specify the actions in order. For actions that use screenshot coordinates, use `anchor_text()` to specify an anchor label or `anchor_image()` to return the bytes of a reference PNG. Add `target()` to select the only matching window automatically. If you omit it, specify the window with `--window`.

| Action | Script API |
| --- | --- |
| Left-click or double-click | `Action::Click(point)`, `Action::DoubleClick(point)` |
| Scroll at a point | `Action::scroll(point, ScrollDirection::Down, 3)` |
| Drag within the same window | `Action::drag(start, end)` |
| Set a native text field, slider, or stepper | `Action::set_value("field name or AXIdentifier", "new value")` |
| Press a key or type text | `Action::press_key("cmd+a")`, `Action::type_text("text")` |

Background scrolling and dragging depend on the app and control. If Cua rejects an action, the script stops at that step. Setting a value requires a unique native control and a readback to verify the result. The preview shows only the character count. Recompile older `input-script` WASM components from their Rust source. [Cua macOS action support](https://github.com/trycua/cua/blob/main/libs/cua-driver/docs/action-support.md#native-macos)

Run the following command from the repository root, then open the `script_api` module in the generated documentation.

```sh
cargo doc --locked --no-deps --open
```

Compile and run only scripts you trust. Keep passwords out of scripts because source and build artifacts may remain in the local cache.

### OCR and service updates

- You can skip OCR language setup during installation. To list supported languages later, run `rustomation ocr-languages`. To configure recognition languages, run `rustomation ocr-setup`.
- Before updating the service, wait for any active job to finish. If the service is still running, use `rustomation service shutdown` to close the idle service. Run the commands below from the repository root to install the new binaries and back up the existing service.

```sh
cargo install --path . --locked --force
rustomation service install --update
```

## Development and contributions

See the [contribution guide](CONTRIBUTING.en.md) for local build and test instructions. See the [TODO list](TODO.en.md) for upstream tracking items.
