//! Search helps a person discover a target. Only explicit script rules may
//! resolve it automatically, and a match must be unique.
use crate::run::Window;
use anyhow::{Result, ensure};

wasmtime::component::bindgen!({path: "templates/script/wit", world: "target-spec"});

// These methods operate on host windows, outside the shared script API.
#[doc(hidden)]
impl WindowSelector {
    pub fn validated(self) -> Result<Option<Self>> {
        if self.bundle_id.is_none() && self.app.is_none() && self.title_contains.is_none() {
            return Ok(None);
        }
        ensure!(
            self.bundle_id.is_some() || self.app.is_some(),
            "target() 需要 bundle_id 或 app，請用 cua-driver call list_apps 查詢"
        );
        for value in [&self.bundle_id, &self.app, &self.title_contains]
            .into_iter()
            .flatten()
        {
            ensure!(
                !value.trim().is_empty() && value.len() <= 4096,
                "視窗條件不可空白或超過 4096 bytes"
            );
        }
        Ok(Some(self))
    }

    pub fn matches(&self, w: &Window) -> bool {
        self.bundle_id
            .as_ref()
            .is_none_or(|id| w.bundle_id.as_ref() == Some(id))
            && self.app.as_ref().is_none_or(|app| &w.app == app)
            && self
                .title_contains
                .as_ref()
                .is_none_or(|part| w.title.contains(part))
    }

    pub fn resolve<'a>(&self, windows: &'a [Window]) -> Result<&'a Window> {
        let hits = windows.iter().filter(|w| self.matches(w));
        unique(hits)
    }
}

pub fn unique<'a>(mut windows: impl Iterator<Item = &'a Window>) -> Result<&'a Window> {
    let Some(first) = windows.next() else {
        anyhow::bail!("找不到符合條件的視窗，請用 cua-driver call list_windows 核對視窗標題")
    };
    ensure!(
        windows.next().is_none(),
        "有多個符合的視窗，請縮小條件或明確指定視窗 ID"
    );
    Ok(first)
}

impl Window {
    pub fn rust_target(&self) -> String {
        // Rust's Debug string escaping keeps the window title a literal, even
        // when a web page supplies quotes, newlines or Rust syntax.
        let identity = match &self.bundle_id {
            Some(id) => format!(".bundle_id({id:?})"),
            None => format!(".app({:?})", self.app),
        };
        let title = if self.title.trim().is_empty() {
            String::new()
        } else {
            format!("\n        .title_contains({:?})", self.title)
        };
        format!(
            "pub fn target() -> WindowSelector {{\n    WindowSelector::new()\n        {identity}{title}\n}}"
        )
    }

    pub fn search_score(&self, query: &str) -> Option<usize> {
        score(
            query,
            &[
                &self.app,
                self.bundle_id.as_deref().unwrap_or_default(),
                &self.title,
            ],
        )
    }
}

// Match each word in any one field. Prefer exact matches, prefixes,
// substrings and finally an ordered subsequence (e.g. brv → Brave).
pub fn score(query: &str, fields: &[&str]) -> Option<usize> {
    let fields: Vec<_> = fields.iter().map(|s| s.to_lowercase()).collect();
    query
        .to_lowercase()
        .split_whitespace()
        .map(|word| {
            fields
                .iter()
                .filter_map(|s| {
                    if s == word {
                        return Some(0);
                    }
                    if s.starts_with(word) {
                        return Some(1);
                    }
                    if s.contains(word) {
                        return Some(2);
                    }
                    let mut chars = s.chars();
                    word.chars()
                        .all(|c| chars.any(|next| next == c))
                        .then_some(3)
                })
                .min()
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, title: &str) -> Window {
        Window {
            pid: 7,
            id,
            title: title.into(),
            app: "Brave Browser".into(),
            bundle_id: Some("com.brave.Browser".into()),
            bounds: [0., 0., 100., 100.],
        }
    }

    fn rule() -> WindowSelector {
        WindowSelector {
            bundle_id: Some("com.brave.Browser".into()),
            app: None,
            title_contains: Some("測試表單".into()),
        }
    }

    #[test]
    fn fuzzy_discovery_does_not_authorize_a_partial_match() {
        let w = window(1, "測試表單 - Demo");
        assert!(w.search_score("BRv 測表").is_some());
        assert!(w.search_score("com.brave demo").is_some());
        assert!(w.search_score("表試").is_none());
        assert!(w.search_score("brave").unwrap() < w.search_score("brv").unwrap());
        let mut partial = rule();
        partial.title_contains = Some("測表".into());
        assert!(!partial.matches(&w));
    }

    #[test]
    fn automatic_selection_is_unique_and_never_falls_back_to_name() {
        let mut wrong_app = window(4, "測試表單");
        wrong_app.bundle_id = None;
        let mut list = vec![wrong_app, window(5, "Other")];
        assert!(rule().resolve(&list).is_err());
        list.push(window(6, "測試表單 - Demo"));
        assert_eq!(rule().resolve(&list).unwrap().id, 6);
        list.push(window(7, "測試表單"));
        assert!(rule().resolve(&list).is_err());
        list.remove(2);
        assert_eq!(rule().resolve(&list).unwrap().id, 7);
    }

    #[test]
    fn reject_blank_or_title_only_rules() {
        let mut empty = rule();
        empty.title_contains = Some("   ".into());
        assert!(empty.validated().is_err());
        let mut unbound = rule();
        unbound.bundle_id = None;
        assert!(unbound.validated().is_err());
    }

    #[test]
    fn generated_rust_survives_compilation_and_enforces_the_same_rule() -> Result<()> {
        use crate::{compiler, planner::Runtime, run::Cancel};
        let cache = tempfile::tempdir()?;
        let rt = Runtime::new()?;
        let mut w = window(1, "測試表單 \"a\"\\b\nfoo");
        let base = r#"
            use super::Point;
            pub fn anchor_text() -> String { "搜尋".to_owned() }
            pub fn plan(anchor: Point, _: u32, _: u32) -> Result<Vec<Point>, String> {
                Ok(vec![anchor])
            }
        "#;
        let legacy = compiler::build(cache.path(), base, &Cancel::default())?;
        assert!(rt.load(&legacy.bytes)?.target.is_none());

        for id in [Some("com.brave.Browser".to_owned()), None] {
            w.bundle_id = id;
            let source = format!("{base}\n{}", w.rust_target());
            let component = compiler::build(cache.path(), &source, &Cancel::default())?;
            let script = rt.load(&component.bytes)?;
            let rule = script.target.unwrap();
            assert_eq!(rule.bundle_id, w.bundle_id);
            assert_eq!(rule.title_contains.as_deref(), Some(w.title.as_str()));
            assert!(rule.matches(&w));
            let mut changed = w.clone();
            changed.title.clear();
            assert!(!rule.matches(&changed));
        }
        Ok(())
    }
}
