//! 测试用的胶片包：仓库里的 `data/films/*.toml`（film-data.md 第 4 节：`include_str!` 只在测试里）。

use std::sync::OnceLock;

use crate::film::{FilmModel, FilmStock};

pub const PORTRA_400: &str = include_str!("../../../../../data/films/kodak-portra-400.toml");
pub const VISION3_250D: &str = include_str!("../../../../../data/films/kodak-vision3-250d.toml");
pub const VISION3_500T: &str = include_str!("../../../../../data/films/kodak-vision3-500t.toml");
pub const VISION3_200T: &str = include_str!("../../../../../data/films/kodak-vision3-200t.toml");
pub const ENDURA_PREMIER: &str =
    include_str!("../../../../../data/films/kodak-endura-premier.toml");
pub const PORTRA_ENDURA: &str = include_str!("../../../../../data/films/kodak-portra-endura.toml");

pub fn portra() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(PORTRA_400).unwrap())
}

pub fn vision3() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(VISION3_250D).unwrap())
}

pub fn vision3_500t() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(VISION3_500T).unwrap())
}

pub fn vision3_200t() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(VISION3_200T).unwrap())
}

pub fn endura() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(ENDURA_PREMIER).unwrap())
}

pub fn portra_endura() -> &'static FilmStock {
    static STOCK: OnceLock<FilmStock> = OnceLock::new();
    STOCK.get_or_init(|| FilmStock::from_toml(PORTRA_ENDURA).unwrap())
}

/// M3 跑通的第一对：Portra 400 印到 Endura Premier（D-19）。建一次，各测试共用。
pub fn first_pair() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| FilmModel::build(portra(), endura()).unwrap())
}

/// M4 起默认的一对：Portra 400 印到 Portra Endura（D-34）。建一次，各测试共用。
pub fn default_pair() -> &'static FilmModel {
    static MODEL: OnceLock<FilmModel> = OnceLock::new();
    MODEL.get_or_init(|| FilmModel::build(portra(), portra_endura()).unwrap())
}
