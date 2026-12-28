use crate::selector::{TargetSpec, WindowSelector};
use anyhow::{Context, Result, ensure};
use wasmtime::{
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder,
    component::{Component, Linker, ResourceTable},
};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

wasmtime::component::bindgen!({path:"guest/wit",world:"click-script",additional_derives:[serde::Serialize,serde::Deserialize]});
pub use exports::automation::desktop::planner::Point;

pub struct Runtime {
    engine: Engine,
    linker: Linker<State>,
}

struct State {
    table: ResourceTable,
    wasi: WasiCtx,
    limits: StoreLimits,
}
impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

pub struct Script {
    store: Store<State>,
    guest: ClickScript,
    pub target: Option<WindowSelector>,
}

impl Runtime {
    pub fn new() -> Result<Self> {
        let engine = Engine::new(Config::new().wasm_component_model(true).consume_fuel(true))?;
        let mut linker = Linker::<State>::new(&engine);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker)?;
        Ok(Self { engine, linker })
    }

    #[cfg(target_os = "macos")]
    pub fn validate_interface(&self, bytes: &[u8]) -> Result<()> {
        let component =
            Component::from_binary(&self.engine, bytes).context("無法載入 WASM 元件")?;
        // Check the exported functions without instantiating or running guest code.
        ClickScriptPre::new(self.linker.instantiate_pre(&component)?)
            .context("WASM 與 click-script 的 WIT 介面不相容")?;
        Ok(())
    }

    pub fn load(&self, bytes: &[u8]) -> Result<Script> {
        let component =
            Component::from_binary(&self.engine, bytes).context("無法載入 WASM 元件")?;
        let mut store = Store::new(
            &self.engine,
            State {
                table: ResourceTable::new(),
                wasi: WasiCtx::builder().build(),
                limits: StoreLimitsBuilder::new()
                    .memory_size(32 * 1024 * 1024)
                    .build(),
            },
        );
        store.limiter(|state| &mut state.limits);
        store.set_fuel(5_000_000)?;
        let instance = self
            .linker
            .instantiate(&mut store, &component)
            .context("無法載入 WASM 元件")?;
        let guest = ClickScript::new(&mut store, &instance)
            .context("WASM 與 click-script 的 WIT 介面不相容")?;
        // Legacy components only export planner. Reject malformed target
        // exports instead of silently dropping their selection rules.
        let target = if instance
            .get_export_index(&mut store, None, "target")
            .is_some()
        {
            TargetSpec::new(&mut store, &instance)?
                .call_target(&mut store)
                .context("無法讀取 target()")?
                .validated()?
        } else {
            None
        };
        Ok(Script {
            store,
            guest,
            target,
        })
    }
}

impl Script {
    pub fn anchor(&mut self) -> Result<String> {
        let label = self
            .guest
            .automation_desktop_planner()
            .call_anchor_text(&mut self.store)?;
        ensure!(
            !label.trim().is_empty() && label.len() <= 256,
            "定位文字不可為空或超過 256 bytes"
        );
        Ok(label)
    }
    pub fn plan(&mut self, anchor: Point, width: u32, height: u32) -> Result<Vec<Point>> {
        self.guest
            .automation_desktop_planner()
            .call_plan(&mut self.store, anchor, width, height)
            .context("腳本執行中斷，請檢查迴圈與運算量")?
            .map_err(anyhow::Error::msg)
    }
}
