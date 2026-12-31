//! 以 Wasmtime 載入 WASM 元件，將新舊 WIT 介面轉為相同的 [`Action`] 序列。
//!
//! 重用 [`Runtime`]，每次預覽或執行都透過 [`Runtime::load`] 取得獨立的 [`Script`]。
use crate::{
    anchor_image::AnchorImage,
    selector::{TargetSpec, WindowSelector},
};
use anyhow::{Context, Result, ensure};
use std::{path::Path, sync::Mutex};
use wasmtime::{
    Cache, CacheConfig, Config, Engine, Store, StoreLimits, StoreLimitsBuilder,
    component::{Component, InstancePre, Linker, ResourceTable},
};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

mod legacy {
    wasmtime::component::bindgen!({path: "templates/script/wit", world: "click-script"});
}
mod image_anchor {
    wasmtime::component::bindgen!({path: "templates/script/wit", world: "image-anchor"});
}
wasmtime::component::bindgen!({
    path: "templates/script/wit",
    world: "input-script",
    additional_derives: [serde::Serialize,serde::Deserialize]
});

enum Planner {
    Input(InputScript),
    Legacy(legacy::ClickScript),
}

/// 建立元件實例共用的引擎和 WASI 連結器。
pub struct Runtime {
    engine: Engine,
    linker: Linker<State>,
    last_component: Mutex<Option<PreparedComponent>>,
}

struct PreparedComponent {
    bytes: Vec<u8>,
    pre: InstancePre<State>,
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

/// 單次呼叫的腳本實例，包含記憶體和執行預算。
pub struct Script {
    store: Store<State>,
    guest: Planner,
    image_anchor: Option<image_anchor::ImageAnchor>,
    /// 腳本宣告的選窗規則。若為 `None`，執行時必須指定視窗。
    pub target: Option<WindowSelector>,
}

impl Runtime {
    /// 開啟元件模型與執行預算計量。
    pub fn new() -> Result<Self> {
        Self::new_with_disk_cache(None)
    }

    /// 在指定的快取目錄下重用 Wasmtime 編譯結果。快取不可用時照常載入。
    pub fn with_cache(root: &Path) -> Result<Self> {
        let mut config = CacheConfig::new();
        config.with_directory(root.join("wasmtime"));
        Self::new_with_disk_cache(Cache::new(config).ok())
    }

    fn new_with_disk_cache(cache: Option<Cache>) -> Result<Self> {
        let engine = Engine::new(
            Config::new()
                .wasm_component_model(true)
                .consume_fuel(true)
                .cache(cache),
        )?;
        let mut linker = Linker::<State>::new(&engine);
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker)?;
        Ok(Self {
            engine,
            linker,
            last_component: Mutex::new(None),
        })
    }

    fn prepare_component(&self, bytes: &[u8]) -> Result<InstancePre<State>> {
        let mut last = self.last_component.lock().unwrap();
        if let Some(cached) = last.as_ref().filter(|cached| cached.bytes == bytes) {
            return Ok(cached.pre.clone());
        }
        let component =
            Component::from_binary(&self.engine, bytes).context("無法載入 WASM 元件")?;
        let pre = self.linker.instantiate_pre(&component)?;
        *last = Some(PreparedComponent {
            bytes: bytes.to_vec(),
            pre: pre.clone(),
        });
        Ok(pre)
    }

    #[cfg(target_os = "macos")]
    /// 僅檢查可連結性和規劃介面，無須執行元件程式碼。
    pub fn validate_interface(&self, bytes: &[u8]) -> Result<()> {
        let pre = self.prepare_component(bytes)?;
        if pre
            .component()
            .get_export_index(None, "anchor-image")
            .is_some()
        {
            image_anchor::ImageAnchorPre::new(pre.clone())
                .context("WASM 的 anchor-image 匯出格式不相容")?;
        }
        if pre.component().get_export_index(None, "actions").is_some() {
            InputScriptPre::new(pre)
                .context("WASM 與 input-script 的 WIT 介面不相容，請重新編譯腳本")?;
        } else {
            legacy::ClickScriptPre::new(pre).context("WASM 缺少相容的操作規劃介面")?;
        }
        Ok(())
    }

    /// 載入新式操作元件或舊式點擊元件，讀取並驗證選窗條件。
    pub fn load(&self, bytes: &[u8]) -> Result<Script> {
        let pre = self.prepare_component(bytes)?;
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
        let instance = pre.instantiate(&mut store).context("無法載入 WASM 元件")?;
        let guest = if instance
            .get_export_index(&mut store, None, "actions")
            .is_some()
        {
            Planner::Input(
                InputScript::new(&mut store, &instance)
                    .context("WASM 與 input-script 的 WIT 介面不相容，請重新編譯腳本")?,
            )
        } else {
            Planner::Legacy(
                legacy::ClickScript::new(&mut store, &instance)
                    .context("WASM 缺少相容的操作規劃介面")?,
            )
        };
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
        let image_anchor = if instance
            .get_export_index(&mut store, None, "anchor-image")
            .is_some()
        {
            Some(
                image_anchor::ImageAnchor::new(&mut store, &instance)
                    .context("WASM 的 anchor-image 匯出格式不相容")?,
            )
        } else {
            None
        };
        Ok(Script {
            store,
            guest,
            image_anchor,
            target,
        })
    }
}

impl Script {
    pub(crate) fn anchor_image(&mut self) -> Result<Option<AnchorImage>> {
        let Some(export) = &self.image_anchor else {
            return Ok(None);
        };
        export
            .call_anchor_image(&mut self.store)
            .context("無法讀取 anchor_image()")?
            .map(AnchorImage::new)
            .transpose()
    }

    /// Empty when the script omits anchor_text().
    pub fn anchor(&mut self) -> Result<String> {
        let label = match &self.guest {
            Planner::Input(input) => input.call_anchor_text(&mut self.store)?,
            Planner::Legacy(legacy) => Some(
                legacy
                    .automation_desktop_planner()
                    .call_anchor_text(&mut self.store)?,
            ),
        };
        let Some(label) = label else {
            return Ok(String::new());
        };
        ensure!(
            !label.trim().is_empty() && label.len() <= 256,
            "定位文字不可為空或超過 256 bytes"
        );
        Ok(label)
    }

    /// Normalize both WIT generations into a single ordered sequence.
    pub fn plan(&mut self, anchor: Point, width: u32, height: u32) -> Result<Vec<Action>> {
        let outcome = match &self.guest {
            Planner::Input(input) => input.call_actions(&mut self.store, anchor, width, height),
            Planner::Legacy(legacy) => {
                let anchor = legacy::exports::automation::desktop::planner::Point {
                    x: anchor.x,
                    y: anchor.y,
                };
                legacy
                    .automation_desktop_planner()
                    .call_plan(&mut self.store, anchor, width, height)
                    .map(|result| {
                        result.map(|points| {
                            points
                                .into_iter()
                                .map(|p| Action::Click(Point { x: p.x, y: p.y }))
                                .collect()
                        })
                    })
            }
        };
        outcome
            .context("腳本執行中斷，請檢查迴圈與運算量")?
            .map_err(anyhow::Error::msg)
    }
}
