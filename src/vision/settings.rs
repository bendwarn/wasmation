//! User-selected Vision OCR languages, shared by the CLI and desktop service.
use crate::ipc;
use anyhow::{Context, Result, ensure};
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSArray, NSString};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, IsTerminal, Write},
    os::unix::fs::DirBuilderExt,
    path::Path,
};

const CONFIG: &str = "ocr.json";
const DEFAULT_LANGUAGES: [&str; 2] = ["zh-Hant", "en-US"];

#[derive(Serialize, Deserialize)]
struct Selection {
    languages: Vec<String>,
}

#[derive(Serialize)]
pub struct LanguageStatus {
    pub vision_revision: usize,
    pub configured_languages: Vec<String>,
    pub supported_languages: Vec<String>,
}

pub(super) fn configured_languages() -> Result<Vec<String>> {
    Ok(load(&ipc::directory()?)?.languages)
}

pub fn language_status() -> Result<LanguageStatus> {
    let languages = configured_languages()?;
    autoreleasepool(|_| {
        let profile = super::recognition_request(&languages)?;
        // SAFETY: this request is initialized and confined to this thread.
        let vision_revision = unsafe { profile.request.revision() };
        Ok(LanguageStatus {
            vision_revision,
            configured_languages: language_codes(&profile.configured),
            supported_languages: language_codes(&profile.supported),
        })
    })
}

fn language_codes(languages: &NSArray<NSString>) -> Vec<String> {
    languages
        .iter()
        .map(|language| language.to_string())
        .collect()
}

fn load(dir: &Path) -> Result<Selection> {
    let path = dir.join(CONFIG);
    match fs::read(&path) {
        Ok(data) => {
            let selection: Selection = serde_json::from_slice(&data)
                .with_context(|| format!("無法讀取 OCR 設定 {}", path.display()))?;
            ensure!(
                !selection.languages.is_empty(),
                "OCR 設定需包含至少一種語言"
            );
            Ok(selection)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Selection {
            languages: DEFAULT_LANGUAGES.into_iter().map(String::from).collect(),
        }),
        Err(error) => Err(error).with_context(|| format!("無法讀取 {}", path.display())),
    }
}

pub fn setup(arguments: &[String], json: bool) -> Result<()> {
    ensure!(
        !arguments.is_empty() || (!json && io::stdin().is_terminal()),
        "請提供 OCR 語言代碼，例如 rustomation ocr-setup zh-Hant,en-US"
    );
    let dir = ipc::directory()?;
    let supported = autoreleasepool(|_| -> Result<_> {
        let supported = super::supported_languages(&super::base_request())?;
        Ok(language_codes(&supported))
    })?;
    ensure!(!supported.is_empty(), "Vision 沒有回報支援的 OCR 語言");

    let selection = if arguments.is_empty() {
        let mut current = load(&dir)?.languages;
        current.retain(|language| supported.contains(language));
        if current.is_empty() {
            current.push(supported[0].clone());
        }
        eprintln!("Vision 支援的 OCR 語言　{}", supported.join(", "));
        loop {
            eprint!(
                "輸入要驗證的語言代碼，以逗號分隔［{}］，或輸入 skip 跳過　",
                current.join(",")
            );
            io::stderr().flush()?;
            let mut answer = String::new();
            if io::stdin().read_line(&mut answer)? == 0
                || answer.trim().eq_ignore_ascii_case("skip")
            {
                return Ok(());
            }
            let answer = answer.trim();
            let requested = if answer.is_empty() {
                current.join(",")
            } else {
                answer.to_owned()
            };
            match select(&[requested], &supported) {
                Ok(selection) => break selection,
                Err(error) => eprintln!("{error}"),
            }
        }
    } else {
        select(arguments, &supported)?
    };

    eprintln!(
        "用本機測試圖驗證 {}，首次模型準備最多等待 {} 秒…",
        selection.languages.join(", "),
        super::SETUP_TIMEOUT.as_secs()
    );
    verify_and_save(&dir, &selection, super::verify)?;
    if json {
        println!("{}", serde_json::to_string(&selection)?);
    } else {
        println!("OCR 驗證通過並已儲存　{}", selection.languages.join(", "));
    }
    Ok(())
}

fn select(arguments: &[String], supported: &[String]) -> Result<Selection> {
    let mut languages = Vec::new();
    for code in arguments
        .iter()
        .flat_map(|arg| arg.split(','))
        .map(str::trim)
    {
        if code.is_empty() {
            continue;
        }
        let language = supported
            .iter()
            .find(|candidate| candidate.eq_ignore_ascii_case(code))
            .with_context(|| format!("Vision 不支援 OCR 語言「{code}」"))?;
        if !languages.contains(language) {
            languages.push(language.clone());
        }
    }
    ensure!(!languages.is_empty(), "請選擇至少一種 OCR 語言");
    Ok(Selection { languages })
}

fn verify_and_save(
    dir: &Path,
    selection: &Selection,
    verify: impl FnOnce(&[String]) -> Result<Vec<String>>,
) -> Result<()> {
    let verified = verify(&selection.languages)?;
    let missing: Vec<_> = selection
        .languages
        .iter()
        .filter(|code| !verified.contains(code))
        .map(String::as_str)
        .collect();
    ensure!(
        missing.is_empty(),
        "測試圖未能驗證 OCR 語言「{}」",
        missing.join(", ")
    );

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    ipc::check_directory(dir)?;
    let mut draft = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut draft, selection)?;
    draft.write_all(b"\n")?;
    draft.persist(dir.join(CONFIG))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_keeps_priority_and_requires_supported_languages() -> Result<()> {
        let supported = ["en-US".into(), "zh-Hant".into(), "ja-JP".into()];
        let selection = select(&[" zh-hant, JA-jp,zh-Hant ".into()], &supported)?;
        assert_eq!(selection.languages, ["zh-Hant", "ja-JP"]);
        assert!(select(&["ja-JP,invalid".into()], &supported).is_err());
        assert!(select(&[", ".into()], &supported).is_err());
        Ok(())
    }

    #[test]
    fn setup_persists_only_a_fully_verified_selection() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("state");
        let default: Vec<_> = DEFAULT_LANGUAGES.into_iter().map(String::from).collect();
        let selection = Selection {
            languages: vec!["ja-JP".into(), "en-US".into()],
        };
        assert_eq!(load(&dir)?.languages, default);
        assert!(verify_and_save(&dir, &selection, |_| Ok(vec!["en-US".into()])).is_err());
        assert!(!dir.join(CONFIG).exists());
        verify_and_save(&dir, &selection, |languages| Ok(languages.to_vec()))?;
        assert_eq!(load(&dir)?.languages, selection.languages);

        let failed = Selection {
            languages: vec!["fr-FR".into()],
        };
        assert!(verify_and_save(&dir, &failed, |_| anyhow::bail!("test OCR failure")).is_err());
        assert_eq!(load(&dir)?.languages, selection.languages);
        Ok(())
    }
}
