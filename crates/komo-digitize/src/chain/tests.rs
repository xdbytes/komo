//! 第三层校验的测试。

use std::path::Path;

use super::{PAIRS, datasheets_beside, load, mtf, negatives, render, run, samples};

/// 仓库里的胶片包全部通过第三层校验，`data/validation/chain.toml` 是最新的（改了胶片包、引擎的
/// 模型或检查要重新生成：`cargo run -p komo-digitize -- chain-check data/films data/validation`）。
#[test]
fn repository_chain_passes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let films = root.join("data/films");
    let pairs = load(&films).unwrap();
    let sets = samples::load(&root.join("data/validation/cie")).unwrap();
    let datasheets = datasheets_beside(&films);
    let mtf = mtf::load(&films, &datasheets, &negatives()).unwrap();
    let outcomes = run(&pairs, &sets, &mtf);
    let failed: Vec<_> = outcomes.iter().filter(|o| !o.passed).collect();
    assert!(failed.is_empty(), "不通过：{failed:#?}");
    let path = root.join("data/validation/chain.toml");
    let committed: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let fresh: toml::Value = toml::from_str(&render(&outcomes).unwrap()).unwrap();
    if let Err(at) = crate::check::tests::same(&fresh, &committed, "chain") {
        panic!(
            "chain.toml 不是最新的（{at}），重新运行 komo-digitize chain-check data/films data/validation"
        );
    }
}

/// CSV 解析：取网格上的波长，跳过表头和不在网格上的行，缺波长报错。
#[test]
fn parses_cie_csv() {
    let mut text = String::from("lambda,a,b\n");
    for lambda in (360..=830).step_by(5) {
        text.push_str(&format!(
            "{lambda},{},{}\n",
            f64::from(lambda) / 1000.0,
            0.5
        ));
    }
    let samples = samples::parse(&text).unwrap();
    assert_eq!(samples.len(), 2);
    assert_eq!(samples[0][0], 0.38);
    assert_eq!(samples[0][80], 0.78);
    assert!(samples[1].iter().all(|&v| v == 0.5));
    let short: String = text
        .lines()
        .filter(|l| !l.starts_with("780"))
        .map(|l| format!("{l}\n"))
        .collect();
    assert!(samples::parse(&short).is_err());
}

/// [`PAIRS`] 覆盖每款彩色负片和它的推荐介质（胶片包的 `recommended_paper`，D-54）。
#[test]
fn pairs_follow_recommended_papers() {
    let films = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/films");
    let mut negatives = 0;
    for pair in load(&films).unwrap() {
        if let Some(paper) = &pair.negative.recommended_paper {
            let expected = (pair.negative.id.as_str(), paper.as_str());
            assert!(PAIRS.contains(&expected), "缺 {expected:?}");
            negatives += 1;
        }
    }
    assert!(negatives >= 12);
}
