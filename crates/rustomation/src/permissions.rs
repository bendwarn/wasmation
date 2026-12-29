//! Script estimates never grant access. The native driver checks the actual
//! operation independently, even for macros and precompiled components.
use crate::run::{Mode, Source};
use anyhow::{Context, Result, ensure};
use std::{fmt, path::Path, process::Command};

pub fn driver_executable() -> Result<&'static Path> {
    let path = Path::new("/Applications/CuaDriver.app/Contents/MacOS/cua-driver");
    ensure!(
        path.is_file(),
        "找不到 /Applications/CuaDriver.app，請依 Cua 官方流程安裝 Cua Driver"
    );
    Ok(path)
}

pub fn grant_command() -> Result<Command> {
    let mut command = Command::new(driver_executable()?);
    command.args(["permissions", "grant"]);
    Ok(command)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Permission {
    ScreenRecording,
    Accessibility,
}

impl Permission {
    pub fn name(self) -> &'static str {
        match self {
            Self::ScreenRecording => "螢幕錄製",
            Self::Accessibility => "輔助使用",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::ScreenRecording => "screen_recording",
            Self::Accessibility => "accessibility",
        }
    }

    pub fn reason(self) -> &'static str {
        match self {
            Self::ScreenRecording => "讀取視窗標題或擷取畫面定位文字",
            Self::Accessibility => "對指定視窗點擊、按鍵或輸入文字",
        }
    }

    pub fn open(self) -> Result<()> {
        let url = match self {
            Self::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
            Self::ScreenRecording => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
        };
        let exit = std::process::Command::new("/usr/bin/open")
            .arg(url)
            .status()
            .context("無法開啟系統設定")?;
        ensure!(exit.success(), "請手動開啟「系統設定」的「隱私權與安全性」");
        Ok(())
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Access {
    pub screen_recording: bool,
    pub accessibility: bool,
}

impl Access {
    pub const WINDOWS: Self = Self {
        screen_recording: true,
        accessibility: false,
    };

    pub fn live(mode: Mode) -> Self {
        Usage::INPUT_SCRIPT.live(mode)
    }

    pub fn missing(self, granted: Self) -> Self {
        Self {
            screen_recording: self.screen_recording && !granted.screen_recording,
            accessibility: self.accessibility && !granted.accessibility,
        }
    }

    pub fn items(self) -> impl Iterator<Item = Permission> {
        [
            self.screen_recording.then_some(Permission::ScreenRecording),
            self.accessibility.then_some(Permission::Accessibility),
        ]
        .into_iter()
        .flatten()
    }

    pub fn check(self, granted: Self) -> Result<()> {
        let missing = self.missing(granted);
        if missing != Self::default() {
            return Err(Missing {
                required: self,
                granted,
            }
            .into());
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct Missing {
    pub required: Access,
    pub granted: Access,
}

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = self
            .required
            .missing(self.granted)
            .items()
            .map(|p| p.name())
            .collect::<Vec<_>>()
            .join("」和「");
        write!(
            f,
            "請為 CuaDriver.app 開啟「{names}」，可執行 rustomation permissions --request 開啟官方授權引導。"
        )
    }
}
impl std::error::Error for Missing {}

/// Direct, top-level callbacks in our guest ABI. Parsing does not compile,
/// expand macros, instantiate WASM or read the user's desktop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub target: bool,
    pub anchor: bool,
    pub plan: bool,
}

impl Usage {
    const INPUT_SCRIPT: Self = Self {
        target: false,
        anchor: true,
        plan: true,
    };

    pub fn inspect(source: &Source) -> Result<Self> {
        let Source::Rust(text) = source else {
            // Keyboard-only scripts still capture the window for validation.
            // The optional target has no additional permission cost.
            return Ok(Self::INPUT_SCRIPT);
        };
        let file = syn::parse_file(text).context("Rust 語法尚未完整，暫時無法估算權限")?;
        let mut usage = Self::default();
        for item in file.items {
            if let syn::Item::Fn(function) = item {
                use syn::ext::IdentExt;
                let name = function.sig.ident.unraw();
                usage.target |= name == "target";
                usage.anchor |= name == "anchor_text";
                usage.plan |= name == "plan";
            }
        }
        Ok(usage)
    }

    pub fn live(self, mode: Mode) -> Access {
        Access {
            screen_recording: self.target || self.anchor || self.plan,
            accessibility: self.plan && mode == Mode::Execute,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inspect(text: &str) -> Usage {
        Usage::inspect(&Source::Rust(text.into())).unwrap()
    }

    #[test]
    fn only_top_level_callbacks_contribute() {
        let unrelated = r#"
            // pub fn target() -> WindowSelector {}
            const NOTE: &str = "fn plan() { }";
            mod helper { fn anchor_text() {} }
            impl Test { fn plan() {} }
        "#;
        assert_eq!(inspect(unrelated), Usage::default());
        assert_eq!(
            inspect("pub fn target() {}").live(Mode::Execute),
            Access::WINDOWS
        );
        assert_eq!(
            inspect("pub fn r#anchor_text() {}").live(Mode::Execute),
            Access::WINDOWS
        );
        assert_eq!(
            inspect("fn plan() {}").live(Mode::Execute),
            Access {
                screen_recording: true,
                accessibility: true
            }
        );
        assert!(Usage::inspect(&Source::Rust("fn plan(".to_owned())).is_err());
    }

    #[test]
    fn previews_need_no_click_permission() {
        let usage = inspect(crate::compiler::EXAMPLE);
        assert_eq!(usage.live(Mode::Preview), Access::WINDOWS);
        assert_eq!(
            usage.live(Mode::Execute),
            Access {
                screen_recording: true,
                accessibility: true
            }
        );
        assert!(Access::live(Mode::Preview).check(Access::WINDOWS).is_ok());
        let err = Access::live(Mode::Execute)
            .check(Access::WINDOWS)
            .unwrap_err();
        assert!(err.is::<Missing>());
        assert!(err.to_string().contains("輔助使用"));
        assert!(!err.to_string().contains("螢幕錄製"));
    }

    #[test]
    fn links_only_for_required_and_missing_permissions() {
        use Permission::*;
        for (accessibility, screen_recording, buttons) in [
            (false, false, vec![ScreenRecording, Accessibility]),
            (false, true, vec![Accessibility]),
            (true, false, vec![ScreenRecording]),
            (true, true, vec![]),
        ] {
            let granted = Access {
                accessibility,
                screen_recording,
            };
            assert_eq!(
                Access::live(Mode::Execute)
                    .missing(granted)
                    .items()
                    .collect::<Vec<_>>(),
                buttons
            );
            assert_eq!(
                Access::WINDOWS.missing(granted).items().count(),
                usize::from(!screen_recording)
            );
            assert_eq!(Access::default().missing(granted).items().count(), 0);
        }
    }
}
