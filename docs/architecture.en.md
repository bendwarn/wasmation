# Rustomation CLI architecture

[Traditional Chinese](architecture.md)

The `rustomation` CLI reads `.rs` or `.wasm` scripts, invokes Cargo to compile them when needed, and runs them in Wasmtime. It selects a window using the script's criteria or `--window` and builds an action plan. `rustomation run` submits the plan to Rustomation Service, the local background service, over a Unix socket. The service uses local MCP calls to communicate with CuaDriver.app, which holds the macOS permissions.

`rustomation service install` assembles, signs, and installs the service built by Cargo at `~/Applications/Rustomation Service.app`. It also registers the current CLI path. Install Cua Driver using the [official instructions][cua-install]. If permissions are missing, the preview stops and prompts you to grant them. See the [README](../README.en.md#installation) for build and usage instructions.

## From a Rust script to the first click

> I use `rustomation preview` to check my form script. The CLI finds the only matching window, uses the “Search” label as the anchor, and lists the actions in order. If the build fails, I use the reported line numbers to fix the source and run the preview again.

| User action | CLI feedback | Effect on the target window |
| --- | --- | --- |
| `run` | Compiles or reuses the component, locates the window, and reports dispatch progress | After the checks pass, it waits for a pause in user input before sending actions. |
| `preview` | Lists the actions in order after compiling the script and resolving the anchor | It can read the window and always dispatches zero actions. |
| Ctrl+C or `service stop` | Reports that the job stopped | Prevents further dispatch. Events already sent cannot be recalled. |

### Sequence diagram

This diagram shows the live-window flow when the required permissions are available. Each invocation creates a new job that holds the loaded script, execution mode, and window selection method fixed.

```mermaid
sequenceDiagram
    actor U as User
    participant H as rustomation CLI
    participant C as Cargo
    participant W as Wasmtime
    participant S as Local background service
    participant D as CuaDriver.app
    participant B as Target window
    U->>H: Run preview or run, optionally with --window
    H->>H: Create job and check script cache
    alt First run or build inputs changed
        H-->>U: Report compilation in progress
        H->>C: Apply script template and build for wasm32-wasip2
        C-->>H: Return the .wasm component from this build
    else Same version already validated
        H->>H: Read cached .wasm
    end
    H->>W: Validate WIT and create an instance for this run
    opt Script exports target
        H->>W: target()
        W-->>H: App and window title criteria
    end
    H->>S: Connect to the local socket, start service via macOS if needed
    S->>S: Check the UID and allowed executable path on each connection
    H->>S: List available windows
    S->>D: Check permissions and list windows
    D-->>S: Window data
    S-->>H: App, bundle ID, PID, window ID, title, and bounds
    alt Select window from script criteria
        H->>H: Bind the job to the only matching window
    else Specify window manually
        H->>H: Check that the window matches target() if supplied
    end
    H->>W: anchor-text()
    W-->>H: Search (keyboard-only scripts may omit anchor text)
    H->>S: Locate the specified window and anchor text
    S->>D: Check permissions and read the specified window
    D-->>S: Accessibility tree and screenshot
    S->>S: Find the center of the anchor text if supplied, using Vision if needed
    S-->>H: Anchor point and screenshot dimensions
    H->>W: actions(anchor point, width, height), with the template calling plan
    W-->>H: Ordered list of actions
    H->>H: Validate each action and check the target and cancellation status
    alt Preview
        H-->>U: Show ordered actions and exit
    else Background execution
        H->>S: Submit bound window, anchor text, dimensions, and actions
        S->>S: Revalidate window, anchor, coordinates, and permissions
        loop Process each action in order
            opt User is typing, scrolling, dragging, or using shortcuts
                S->>S: Wait for an input pause and recheck the anchor and cancellation status
            end
            S->>S: Check permissions, window, and cancellation status
            alt Click
                S->>D: click(specified window, screenshot coordinates, background)
            else Keystroke or text
                S->>D: press_key or type_text with PID and window ID
            end
            D->>B: Dispatch action to the target window
            D-->>S: Dispatch method and result
            S->>S: Check background dispatch result
            S-->>H: Return progress
            H-->>U: Report number of actions dispatched
        end
    end
```

**The first action on the target window occurs when Cua sends the first input event.** Until then, WASM only produces a plan. Once the driver reports dispatch, check the window to confirm the effect.

### Rebuild and stop conditions

```mermaid
flowchart TD
    Start(["Invoke run or preview"]) --> Bind["Fix the script, mode, and window selection method"]
    Bind --> Source{"Script format?"}
    Source -->|WASM| Load
    Source -->|Rust| Cached{"Matching cached WASM?"}
    Cached -->|Yes| Load["Load the component in Wasmtime and check its interface"]
    Cached -->|No| Build["Compile the script with Cargo"]
    Build --> Built{"Did this build produce a component?"}
    Built -->|No| Error["Report build errors and skip older artifacts"]
    Built -->|Yes| Load
    Load --> Ready{"Component compatible with WIT?"}
    Ready -->|No| Halt["Stop with a reason and dispatch zero clicks"]
    Ready -->|Yes| IPC{"Service available and client allowed?"}
    IPC -->|No| Halt
    IPC -->|Yes| Auto{"Select window from script criteria?"}
    Auto -->|Yes| Match{"Criteria specified and exactly one match?"}
    Match -->|No| Halt
    Match -->|Yes| Access{"Matching window and valid permissions?"}
    Auto -->|Manual| Access
    Access -->|No| Halt
    Access -->|Yes| Observe["Capture the specified window, resolve the anchor as needed, and plan actions"]
    Observe --> Valid{"Valid anchor and actions?"}
    Valid -->|No| Halt
    Valid -->|Yes| Mode{"Execution mode?"}
    Mode -->|Preview| Preview(["Show action order with zero dispatches"])
    Mode -->|Run| Submit{"Did the service revalidate the full batch and anchor?"}
    Submit -->|No| Stop
    Submit -->|Yes| Input{"User input in progress?"}
    Input -->|Yes| Wait["Wait for an input pause while allowing cancellation"]
    Wait --> CheckAnchor{"Anchor still verifiable and screenshot dimensions unchanged?"}
    CheckAnchor -->|No| Stop
    CheckAnchor -->|Yes| Guard
    Input -->|No| Guard{"Target valid and job active?"}
    Guard -->|No| Stop(["Stop further dispatch"])
    Guard -->|Yes| Click["Cua sends the next click, keystroke, or text"]
    Click --> Result{"Valid window, successful background dispatch, and checks passed?"}
    Result -->|No or unknown| Stop
    Result -->|Yes| More{"More actions?"}
    More -->|Yes| Input
    More -->|No| Done(["Finish"])
```

The [macOS background execution code](../src/desktop/background.rs) registers a user-initiated activity with `NSProcessInfo` when it binds the target, allowing the system to sleep normally. It ends the activity when the job finishes, is cancelled, or fails. The background service uses Core Graphics to check mouse buttons, modifier keys, and recent input. It hides the automation cursor in a Cua session dedicated to the CLI. Cua may still briefly change focus during background dispatch. If you switch to the same target window, the service waits for a pause in keyboard and mouse input, then checks the target and anchor before continuing.

If a background click moves keyboard focus to a different window in the same app, the service attempts to restore the original frontmost window after dispatching that step. It checks the foreground app, window order, and recent keyboard and mouse input before restoring focus.

The service accepts one desktop job at a time. Other clients can still check status and stop the job. If Ctrl+C exits the CLI, the service cancels the job when it detects the disconnect. The service rechecks the cancellation flag after validating the target and before writing to Cua's MCP connection. Actions already dispatched may still be in progress. Vision runs in a separate process that the service terminates and reaps on cancellation or if recognition takes more than 12 seconds. Clicks that Cua confirms it sent through a background route count toward dispatch progress. The service continues to the next step even if the window looks the same.

### Building a loadable component from one `.rs` file

Provide `plan(...)` and, if the plan includes clicks, either `anchor_text()` or `anchor_image()`. You can add `target()` to specify window criteria. The project maintains a small Rust library template that provides `Action`, `Point`, `WindowSelector`, `Cargo.toml`, `Cargo.lock`, WIT, and [`wit-bindgen` export code][guest-bindgen]. The CLI places the loaded source in the template's `src/script.rs` and maps compiler diagnostics back to line numbers in the user's file. A standalone program with only `fn main()` needs to adopt the script interface first.

Use the [built-in keyboard example](../templates/script/src/script.rs) to type into a test window. The root Cargo package provides the CLI and background service. It embeds the Rust API, WIT, and separate lockfile from [`templates/script`](../templates/script/) so scripts in the cache can build with `--locked`.

The CLI runs the following command in the cached script project and takes the component from the `cdylib` artifact. Rust's [`wasm32-wasip2` target][rust-component] produces WebAssembly components directly.

```sh
cargo build --locked --lib --target wasm32-wasip2 --message-format=json
```

- **First build.** Install Rust, Cargo, the `wasm32-wasip2` standard library, and the template dependencies. If the target is missing, the CLI prompts you to run `rustup target add wasm32-wasip2`. Loading a compatible `.wasm` directly skips Cargo.
- **Build validation.** The CLI checks the exit status and [Cargo's JSON messages][cargo-json]. It uses only the `.wasm` listed in the `compiler-artifact` for the target package in the current build. On failure, it shows `compiler-message` diagnostics and tool errors without falling back to old artifacts.
- **Repeat runs.** The CLI identifies the WASM version from the source, template, WIT, locked dependencies, Rust toolchain, target, and build options. A cache hit in `components/` skips the Cargo build. Wasmtime reuses its compilation results through `wasmtime/` and plans actions with a fresh Store and instance for each run.
- **Compilation and execution.** Cargo [build scripts][cargo-scripts] and [procedural macros][rust-macros] run in the local build environment. The first release builds scripts you write with trusted template dependencies. Wasmtime's restrictions apply from the point at which it loads the component.

## Components and responsibilities

The CLI runs scripts in its own process with [Wasmtime][wasmtime]. The background service manages submitted jobs and delegates desktop actions to CuaDriver.app over local stdio MCP.

```mermaid
flowchart TD
    subgraph CLIProcess["rustomation CLI process"]
        CLI["Select windows, plan actions, and report progress"]
        Wasm["WASM runtime<br/>Wasmtime"]
        CLI -->|Anchor point and image dimensions via WIT| Wasm
        Wasm -->|Ordered action plan| CLI
    end
    Build["Cargo and rustc<br/>Compile scripts in the background"]
    Service["Local background service<br/>Rustomation Service"]
    Driver["CuaDriver.app<br/>macOS permissions, screenshots, and input"]
    OCR["macOS Vision<br/>Recognize text in window screenshots"]
    App["Target window, such as Brave"]
    CLI -->|.rs when compilation is needed| Build
    Build -->|.wasm or compiler diagnostics| CLI
    CLI <-->|Local Unix socket| Service
    Service -->|Local stdio MCP| Driver
    Driver --> App
    Driver -->|Window snapshot| Service
    CLI -->|Local screenshot preview with text anchoring| OCR
    OCR -->|Text and positions| CLI
    Service -->|Screenshot when text anchoring is needed| OCR
    OCR -->|Text and positions| Service
```

| Component | Responsibility | Implementation |
| --- | --- | --- |
| CLI | Reads scripts, selects a window, validates the plan, and reports previews and progress | Use `--json` for structured output. |
| WASM runtime (Wasmtime) | Loads components that match the WIT interface and calls script functions | Shares a Wasmtime Engine with `consume_fuel` enabled. Each run creates its own Store and limits computation with [`set_fuel`][wasmtime-store]. |
| Local background service (Rustomation Service) | Reads the specified window, locates the anchor, revalidates the plan, and hands it off to Cua | Runs one desktop job at a time and handles waiting, cancellation, and dispatch progress. |
| Desktop operations | Uses Cua to get [window snapshots][cua-state], accessibility elements, and screenshots, and sends clicks, keystrokes, and text to the specified window | The `DesktopDriver` interface abstracts the transport to Cua. Tests can substitute a driver that only records actions. |
| Text recognition | Uses Apple Vision on macOS with the existing Traditional Chinese and English recognition settings | Recognizes text in Cua window screenshots or local preview images and returns pixel coordinates measured from the top left. |

## Local service protocol

The client connects through [client.rs](../src/client.rs), and the service accepts connections in [server.rs](../src/server.rs). [ipc.rs](../src/ipc.rs) defines the v1 requests and replies. The service runs as the same user as the client and listens at `~/.rustomation/desktop-v1.sock`. The directory mode is `0700`, and the socket mode is `0600`. The service acquires a lock on startup to prevent a second instance from removing an active socket.

macOS provides the peer's user and process identity. The service accepts only processes running under the same user account whose executable paths are listed in `~/.rustomation/clients`. The CLI also checks the service's executable path. The local implementation identifies clients by path and does not verify signatures. A same-account process that can edit the allowlist or replace a listed executable can still gain the same capabilities. Register only third-party programs you trust.

Each connection accepts one request. A 4-byte unsigned big-endian payload length precedes the UTF-8 JSON. The length excludes the header. Requests are limited to 256 KiB, and individual replies to 48 MiB. The JSON payload for a status request is `{"op":"status"}`.

| op | Behavior |
| --- | --- |
| `status`, `stop`, `shutdown` | Read progress, stop the current job, or shut down the idle service. The service does not queue new jobs. |
| `permissions` | Accepts a Boolean `request`. A status query connects to Cua while the service is idle and reads permission status directly while a desktop job is active. Passing `true` opens Cua's guided permissions setup. |
| `apps`, `windows` | Get available apps or visible windows. |
| `locate` | Accepts `window`, `label`, `mode`, and `image`. Returns the width and height in pixels, the anchor point, and an optional preview image. |
| `locate_image` | Uses a Base64-encoded reference PNG in `reference` in place of the text label and returns the same anchor information. |
| `run` | Accepts `plan` and `detach`. The service resolves the anchor again and validates the full batch. It streams `message`, `clicked`, `key_sent`, or `action_sent` (dispatch progress), followed by `done` or an error. |
| `run_image` | Accepts an image-based plan with `plan.anchor_image`. The service resolves the anchor again using the same reference PNG and dispatches the actions through the same flow. |

`plan.actions` carries an ordered list of `Click`, `DoubleClick`, `Scroll`, `Drag`, `PressKey`, `TypeText`, or `SetValue` actions. The service still interprets `plan.points` from older clients as clicks. Input text and field values travel over the local socket. The CLI preview shows only the character count.

The service's execution interface accepts only action plans. The service holds the cancellation flag for the current job. The CLI submits `detach: false`, so disconnecting cancels the job. The v1 protocol still accepts `detach: true` to keep the job running after disconnection. To stop a job on its original connection, write the single byte `0x01`. You can also send `stop` over a separate connection. If the reply stream is interrupted, check status before retrying to avoid sending duplicate actions. Jobs exist only in memory and do not replay after the service exits.

## Connecting to CuaDriver.app

The background service launches [`cua-driver mcp --legacy-mcp`][cua-mcp] from `/Applications/CuaDriver.app` and connects to the official daemon over stdio. The [adapter](../src/desktop/mcp.rs) checks the MCP protocol and the required parameters for each tool during initialization. The `cua-driver-contract` dependency in [Cargo.toml](../Cargo.toml) parses data and preserves the IPC format. The verified runtime version is Cua Driver 0.87.0.

1. **Permission checks, window listing, anchoring, and execution** share the service's Cua connection setup. The service calls `check_permissions` to confirm that the official app holds the permissions. If a desktop job is active, a permission query can read `cua-driver permissions status --json` independently.
2. **During execution**, the service keeps the session on one MCP connection. `get_window_state` requests a PNG at the original pixel dimensions. The service checks the process and window IDs, then Cua dispatches each background action in order. Coordinate-based actions are confined to the bound window. `SetValue` also reads the accessibility tree for that window to find an element token from the current snapshot using a unique name or AXIdentifier. It asks Cua to confirm the new value.
3. **On connection failure**, the job stops at the last confirmed step. A new run reconnects and captures the window again. Check the window to determine which dispatched actions took effect.
4. **On shutdown**, the service checks that no desktop job is active, then closes its MCP connection. The Cua daemon has its own lifecycle.

## macOS permissions and script updates

The [permission analysis module](../src/permissions.rs) parses top-level Rust functions with `syn` and estimates the script's permission requirements from its syntax. Strings, comments, nested functions, and methods on other types do not trigger rules for the same names. Macros and conditional compilation may make the estimate incomplete. For WASM, the CLI inspects the `input-script` or legacy `click-script` interface without instantiating the component or calling `target()`.

| Scenario | Permission checks |
| --- | --- |
| Preview against a local image | The preview works without desktop access or permissions. |
| Window listing, `target()`, and anchor functions | Screen Recording covers reading titles and screenshots. Text anchoring uses Vision when the accessibility tree is unavailable. Image anchoring compares screenshots directly. |
| Run a script's `plan()` against a live window | Screen Recording is required to read the window, and Accessibility is required to dispatch actions. The service rechecks permissions before each step and stops if they are revoked. |

Use `rustomation permissions <script>` to check the permissions a script needs. Use `cua-driver permissions status` to check system permissions or `cua-driver permissions grant` to open the official setup guide.

The first release is intended for scripts you write and trust. **Grant system permissions to CuaDriver.app.** Select the Cua Driver entry in both settings panes. Keep the `.rs` source and the rebuildable `.wasm` cache separate and outside the app bundle. Updated scripts take effect on the next run. [macOS permissions setup](../README.en.md#macos-permissions)

| Scenario | Behavior |
| --- | --- |
| First use or permissions revoked | The service checks Accessibility and Screen Recording through [Cua's permissions interface][cua-permissions]. Open the guided setup and recheck permissions when you return. |
| Add or change a script that uses the current interface | The CLI loads the new component and checks WIT compatibility. Actions use the Cua app's existing permissions. |
| Update the CLI or service | The CLI continues to use the registered path. The service and the official Cua Driver update independently. |
| Future support for third-party scripts | Define which windows scripts can read, which actions they can perform, and which interfaces WASM scripts can call. |

## Rust script interface

The Rustomation host and script template share the [Rust API methods](../templates/script/src/api.rs). Run `cargo doc --locked --no-deps --open` from the repository root and open the `script_api` module for the complete interface and examples. The [WIT file](../templates/script/wit/desktop.wit) defines all component exports.

| WIT world | Component exports and CLI behavior |
| --- | --- |
| `input-script` | `anchor-text` returns optional text. `actions` returns an ordered list of `click`, `double-click`, `scroll`, `drag`, `press-key`, `type-text`, or `set-value` actions. If a script omits the anchor, planning for keyboard and value-setting actions uses the origin. |
| `image-anchor` | The optional `anchor-image` export returns the bytes of a reference PNG. Existing text-anchored components keep their original exports. |
| `click-script` | Legacy components export `planner`. The CLI converts each point returned by `plan` to a click in the original order. |

A Rust script must provide `plan` and return `Result<Vec<Action>, String>` or the legacy `Result<Vec<Point>, String>`. The template also supports `target()`. Each batch can contain up to 256 actions, with a combined limit of 16 KiB for input text and field values. The client and service both validate the entire plan before dispatch.

Keyboard actions go to the specified window. The app's focus determines which field receives them. The service requires Cua to report background dispatch. If dispatch is rejected or the service cannot confirm the route, it stops without retrying. Keystrokes may leave the screen unchanged. If their effect is unknown, the service counts them as dispatched, and whether the app accepted them remains unverified.

`wasmtime::component::bindgen!` generates the Rust bindings between the CLI and WASM components at compile time. The Rust standard library may introduce WASI interfaces. When linking [WASI Preview 2][wasi-linker], Wasmtime uses a [restricted environment][wasi-ctx] with no access to local directories, the external network, or direct keyboard and mouse input. The WIT interface can expand later if scripts need to choose their next step based on the screen after a click.

## Selecting a window

List candidate windows with Cua Driver, then use `rustomation windows --rust` to generate Rust criteria from a single result. At runtime the script criteria must match exactly one window. WASM exports `target()` and has no direct access to the full window list. The original `click-script` interface is still supported, and the new template also provides the `target-spec` export. [CLI usage](../README.en.md#using-the-cli)

| Method | Good for | Constraints and trade-offs |
| --- | --- | --- |
| Cua Driver's app and window lists | Looking up IDs and integrating tools | Filter by app or PID first if needed. |
| Fuzzy search while generating Rust criteria | Finding a target for the first time | Narrow the criteria if several windows match. |
| Generate Rust criteria from a selected window | Everyday script writing | Use a stable substring if the title changes. |
| Enter a window ID manually | Working with several similar windows | The ID applies only to the current instance of that window. |
| Follow the foreground window or cursor | Ad hoc actions | Focus can shift, so this release does not use this method. |
| Browser tab URL | Identical titles on different sites | Requires additional browser integration and is outside this release's scope. |

Cua's `list_apps` returns app names and bundle IDs. `list_windows` returns the PID for each window, and the service uses macOS's `NSRunningApplication` to look up the bundle ID for that PID. If the script specifies a bundle ID and the lookup fails, the window does not match. After automatic selection, the CLI binds the job to the PID, window ID, title, app, and bounds. The service checks this information before each click and stops if it changes.

## Verifying scripts

The [Rust-to-WASM integration tests](../src/run/tests.rs) use a fixed window, screenshot dimensions, and anchor point as inputs and check the planning and dispatch logs. The keyboard and form examples share source files with Rustdoc and go through the normal script compilation and Wasmtime loading flow. Use `preview --image` with a local screenshot to check recognition and points for a live window before running the script. Coordinates start at the top-left corner of the screenshot. Cua uses those exact screenshot pixel coordinates when clicking.

The two-window test calls the Cua adapter directly. It independently checks whether the dispatch method preserves foreground focus during continuous input and delivers actions to the intended windows. Results apply to the tested driver version, actions, and apps. Normal runs still wait for pauses in user input.

The CLI captures the window and plans the actions on every run. After submission, the service checks the screenshot dimensions and anchor point again. Before execution, the anchor check allows a difference of 1 pixel per axis. The service checks cancellation and the target window before each action. After waiting for user input to pause, it can resume with the original click coordinates if the screenshot dimensions match, the anchor differs by at most 4 pixels per axis, and the recaptured anchor region exactly matches the pixels verified before the run. If the service stops, the message reports the change in screenshot dimensions or coordinates.

## Technology choices

| Option | Advantages | Trade-offs |
| --- | --- | --- |
| **Cua Driver, the initial backend** | Targets a specific window, reads its accessibility tree and screenshot, and supports some background actions. | Background input has [platform and app limitations][cua-platform]. The [vision extension][cua-vision] requires a separate installation and is feature-frozen, so the project keeps Apple Vision. |
| Native Swift implementation | Already has Vision integration and grid calculations and can serve as a migration baseline. | The existing `CGEvent` implementation moves the system cursor and works only on macOS. |
| [Enigo][enigo] | Lets Rust programs send keyboard and mouse events directly. | Screenshots, window management, and element location require separate integrations. The first release maintains one backend to keep click behavior consistent. |

The following projects informed the plugin design.

| Project | Approach | Applicability |
| --- | --- | --- |
| RsClaw | Uses [WIT to define desktop interfaces][rs-wit] and [enforces action permissions in the plugin host][rs-host]. | Uses Enigo for [ordinary clicks][rs-click]. Its WASM plugin functions could inform future interactive scripts. |
| Robost 0.1.2 | [Exchanges JSON over WASI standard input and output][robost-host] to make input easy to replay. | Keeps [keyboard and mouse operations][robost-input] and [template matching][robost-vision] independent. This project currently uses WIT for type checking. |
| [Zellij][zellij] | Separates permissions for reading state, changing state, and entering text. | This approach fits future third-party script management. The initial release runs scripts users write themselves without an additional permission interface. |

[wasmtime]: https://docs.wasmtime.dev/api/wasmtime/component/index.html
[wasmtime-store]: https://docs.wasmtime.dev/api/wasmtime/struct.Store.html#method.set_fuel
[wit]: https://component-model.bytecodealliance.org/design/wit.html
[rust-component]: https://component-model.bytecodealliance.org/language-support/building-a-simple-component/rust.html
[guest-bindgen]: https://docs.rs/wit-bindgen/latest/wit_bindgen/macro.generate.html
[cargo-json]: https://doc.rust-lang.org/cargo/reference/external-tools.html
[cargo-scripts]: https://doc.rust-lang.org/cargo/reference/build-scripts.html
[rust-macros]: https://doc.rust-lang.org/reference/procedural-macros.html
[wasi-linker]: https://docs.wasmtime.dev/api/wasmtime_wasi/p2/fn.add_to_linker_sync.html
[wasi-ctx]: https://docs.wasmtime.dev/api/wasmtime_wasi/struct.WasiCtxBuilder.html
[cua-install]: https://cua.ai/docs/cua-driver/quickstart
[cua-mcp]: https://cua.ai/docs/cua-driver/reference/mcp-tools
[cua-permissions]: https://cua.ai/docs/cua-driver/reference/cli/serve-and-configure#cua-driver-permissions
[rs-wit]: https://github.com/rsclaw-ai/rsclaw/blob/44cd96f59a5d865a76cc68b1515e49039536ca6b/crates/rsclaw-plugin/src/wit/world.wit#L278-L330
[rs-host]: https://github.com/rsclaw-ai/rsclaw/blob/44cd96f59a5d865a76cc68b1515e49039536ca6b/crates/rsclaw-plugin/src/wasm_runtime.rs#L3177-L3252
[rs-click]: https://github.com/rsclaw-ai/rsclaw/blob/44cd96f59a5d865a76cc68b1515e49039536ca6b/crates/rsclaw-desktop/src/native.rs#L1988-L2001
[robost-host]: https://docs.rs/crate/robost-plugin-host/0.1.2/source/src/lib.rs
[robost-input]: https://docs.rs/crate/robost-input/0.1.2/source/src/lib.rs
[robost-vision]: https://docs.rs/crate/robost-vision/0.1.2/source/src/lib.rs
[enigo]: https://github.com/enigo-rs/enigo
[zellij]: https://zellij.dev/documentation/plugin-api-permissions
[cua-click]: https://cua.ai/docs/cua-driver/reference/mcp-tools/click-and-type
[cua-state]: https://cua.ai/docs/cua-driver/reference/mcp-tools/apps-windows-and-screen
[cua-vision]: https://cua.ai/docs/cua-driver/guides/visual-regions
[cua-platform]: https://cua.ai/docs/cua-driver/concepts/platform-support
