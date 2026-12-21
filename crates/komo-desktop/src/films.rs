//! 胶片包：启动时从程序的资源目录读出全部胶片包，交给引擎（`docs/specs/film-data.md` 第 6 节）。
//!
//! - 打包后：macOS 是程序包的 `Contents/Resources/films/`，Windows 与 Linux（含 Velopack AppImage
//!   的 `usr/bin/films/`）是程序目录下的 `films/`，Linux 同时回退查找 `../share/komo/films/`；
//! - 开发时（`cargo run`）：仓库的 `data/films/`。
//!
//! 只读，不写（AGENTS.md 底线 4 管的是写）。目录里除了手写的 `stocks.toml` 都是胶片包；读不了的
//! 记日志后跳过，引擎按编号找不到时用默认的一对渲染并提示（film-data.md 第 5 节）。

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use komo_core::film::{FilmLibrary, FilmStock};

/// 依次试这几个目录，用第一个存在的。
fn candidates() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        dirs.push(exe_dir.join("../Resources/films"));
        dirs.push(exe_dir.join("films"));
        dirs.push(exe_dir.join("../share/komo/films"));
    }
    dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films"));
    dirs
}

/// 读出全部胶片包。一个也读不出来、或者凑不成一对（缺负片或缺相纸）时报错。
pub fn load() -> Result<FilmLibrary> {
    let dir = candidates()
        .into_iter()
        .find(|dir| dir.is_dir())
        .context("找不到胶片数据的目录 films/")?;
    let mut stocks = Vec::new();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
        .with_context(|| format!("读 {}", dir.display()))?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "toml")
                && path.file_name().is_some_and(|name| name != "stocks.toml")
        })
        .collect();
    entries.sort();
    for path in entries {
        match std::fs::read_to_string(&path)
            .map_err(anyhow::Error::from)
            .and_then(|text| FilmStock::from_toml(&text).map_err(anyhow::Error::from))
        {
            Ok(stock) => {
                log::info!(
                    "胶片包 {}（{}，数据 {}）",
                    stock.id,
                    stock.name,
                    stock.data_version
                );
                stocks.push(stock);
            }
            Err(error) => log::warn!("胶片包 {} 读不了，跳过：{error}", path.display()),
        }
    }
    FilmLibrary::new(stocks).with_context(|| format!("{} 里的胶片包不够用", dir.display()))
}

#[cfg(test)]
mod tests {
    use komo_core::film::{DEFAULT_NEGATIVE, DEFAULT_PAPER, FilmModel, StockKind};

    #[test]
    fn retired_stocks_resolve_to_installed_films() {
        let library = super::load().unwrap();
        let pair = library.resolve("kodak-vision3-200t", "kodak-vision-premier-2393");
        assert!(pair.missing.is_empty());
        assert_eq!(pair.negative.id, "kodak-vision3-500t");
        assert_eq!(pair.paper.id, "kodak-vision-2383");
        for (old, target, paper) in [
            (
                "fujicolor-pro-160c",
                "fujicolor-superia-xtra-400",
                "kodak-ultra-endura",
            ),
            (
                "fujicolor-c200",
                "fujicolor-superia-xtra-400",
                "kodak-ultra-endura",
            ),
            ("kodak-ektachrome-e100vs", "kodak-ektachrome-e100", ""),
            (
                "kodak-double-x-5222",
                "kodak-tri-x-400",
                "ilford-multigrade-fb-warmtone",
            ),
        ] {
            let resolved = library.resolve(old, paper);
            assert!(resolved.missing.is_empty(), "{old}");
            assert_eq!(resolved.negative.id, target);
            if !paper.is_empty() {
                assert_eq!(resolved.paper.id, paper);
            }
            assert_eq!(
                library.recommended_paper(old),
                library.recommended_paper(target)
            );
        }
    }

    /// 开发时读仓库的 data/films/：全部胶片包都可读且能与默认相纸成功建表。
    #[test]
    fn repository_films_load() {
        let library = super::load().unwrap();
        for id in [
            "fujicolor-pro-400h",
            "fujicolor-superia-xtra-400",
            "fujifilm-eterna-vivid-160",
            "fujifilm-reala-500d",
            "kodak-ektar-100",
            "kodak-gold-200",
            "kodak-portra-160",
            "kodak-portra-400",
            "kodak-pro-image-100",
            "kodak-ultramax-400",
            "kodak-vision3-500t",
            "fujichrome-astia-100f",
            "fujichrome-provia-100f",
            "fujichrome-velvia-50",
            "fujichrome-velvia-100",
            "kodak-ektachrome-e100",
            "kodak-kodachrome-64",
            "kodak-endura-premier",
            "kodak-portra-endura",
            "kodak-supra-endura",
            "kodak-ultra-endura",
            "fujicolor-ever-beauty-type-ii",
            "kodak-vision-2383",
            "kodak-tri-x-400",
            "kodak-t-max-100",
            "kodak-t-max-400",
            "ilford-multigrade-v-rc",
            "ilford-multigrade-fb-warmtone",
        ] {
            assert!(library.get(id).is_some(), "{id}");
        }
        for print_id in [DEFAULT_PAPER, "kodak-vision-2383"] {
            let paper = library.get(print_id).unwrap();
            for neg in library
                .stocks()
                .filter(|stock| stock.kind == StockKind::Negative)
            {
                FilmModel::build(&neg, &paper)
                    .unwrap_or_else(|e| panic!("{} → {} 建表失败：{e}", neg.id, paper.id));
            }
        }
        // 每款彩色正片（反转片）直接透射扫描建表。
        let reversals: Vec<_> = library
            .stocks()
            .filter(|stock| stock.kind == StockKind::Reversal)
            .collect();
        assert_eq!(reversals.len(), 6);
        for rev in reversals {
            FilmModel::build_reversal(&rev)
                .unwrap_or_else(|e| panic!("反转片 {} 建表失败：{e}", rev.id));
        }
        // 黑白负片 × 黑白相纸两两建表（第 22 节）。
        let bw_papers: Vec<_> = library
            .stocks()
            .filter(|stock| stock.kind == StockKind::BwPaper)
            .collect();
        assert_eq!(bw_papers.len(), 2);
        for neg in library
            .stocks()
            .filter(|stock| stock.kind == StockKind::BwNegative)
        {
            for paper in &bw_papers {
                FilmModel::build(&neg, paper)
                    .unwrap_or_else(|e| panic!("{} → {} 建表失败：{e}", neg.id, paper.id));
            }
        }
        // 每款相纸、电影正片也和默认负片建一次表。
        let negative = library.get(DEFAULT_NEGATIVE).unwrap();
        for print in library.stocks().filter(|stock| stock.kind.is_print_media()) {
            FilmModel::build(&negative, &print)
                .unwrap_or_else(|e| panic!("{} → {} 建表失败：{e}", negative.id, print.id));
        }
    }
}
