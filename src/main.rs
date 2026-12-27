mod compiler;
#[cfg(target_os = "macos")]
mod desktop;
mod planner;
mod run;
mod ui;
#[cfg(target_os = "macos")]
mod vision;
mod worker;

use anyhow::{Context, Result};
use run::{Cancel, Demo, Frame, Job, Mode, Progress, Source};
use std::path::{Path, PathBuf};

fn cache_dir() -> Result<PathBuf> {
    Ok(dirs::cache_dir()
        .context("找不到使用者快取目錄")?
        .join("dev.bendwarn.automation"))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => ui::launch(),
        [mode] if mode == "--demo" => demo(Mode::Execute, None)?,
        [mode] if mode == "--preview" => demo(Mode::Preview, None)?,
        [mode, file] if mode == "--preview" => demo(Mode::Preview, Some(Path::new(file)))?,
        _ => anyhow::bail!("用法：automation [--demo | --preview [圖片路徑]]"),
    }
    Ok(())
}

// Command-line entry points deliberately never construct the live desktop driver.
fn demo(mode: Mode, file: Option<&Path>) -> Result<()> {
    let rt = planner::Runtime::new()?;
    let job = Job {
        source: Source::Rust(compiler::EXAMPLE.into()),
        mode,
        cancel: Cancel::default(),
        prior: None,
    };
    let mut image;
    let mut sim = Demo;
    let driver: &mut dyn run::DesktopDriver = if let Some(path) = file {
        image = Picture(std::fs::read(path)?);
        &mut image
    } else {
        &mut sim
    };
    let mut count = 0;
    job.run(&rt, &cache_dir()?, driver, |event| match event {
        Progress::Status(s) => println!("{s}"),
        Progress::Plan(p) => {
            println!(
                "{}  {}×{}  {} 個點",
                p.label,
                p.frame.width,
                p.frame.height,
                p.points.len()
            );
            for (i, pt) in p.points.iter().enumerate() {
                println!("{}  {:.1}, {:.1}", i + 1, pt.x, pt.y);
            }
        }
        Progress::Clicked(n) => count = n,
    })?;
    println!("模擬 {count} 次，真實點擊 0 次");
    Ok(())
}

struct Picture(Vec<u8>);
impl run::DesktopDriver for Picture {
    #[cfg(target_os = "macos")]
    fn locate(&mut self, label: &str) -> Result<Frame> {
        let (width, height) = image::ImageReader::new(std::io::Cursor::new(&self.0))
            .with_guessed_format()?
            .into_dimensions()?;
        let anchor = vision::anchor(&self.0, label, width, height)?;
        Ok(Frame {
            width,
            height,
            anchor,
            image: None,
        })
    }
    #[cfg(not(target_os = "macos"))]
    fn locate(&mut self, _: &str) -> Result<Frame> {
        anyhow::bail!("圖片辨識目前需要 macOS")
    }
    fn check_target(&mut self) -> Result<()> {
        anyhow::bail!("圖片只支援預覽")
    }
    fn click(&mut self, _: planner::Point) -> Result<()> {
        anyhow::bail!("圖片只支援預覽")
    }
}
