/* eslint-disable */
// 此文件由 web/scripts/build-catalog.mjs 自动生成，请勿手改。
// 数据来源：data/films/*.toml（共 34 款，不含 stocks.toml，不含 81 点原始光谱数组，遵守 D-27）。

export type CatalogStockKind =
  | 'negative'
  | 'reversal'
  | 'bw_negative'
  | 'paper'
  | 'print_film'
  | 'bw_paper';

export type CatalogBrand = 'Kodak' | 'Fujifilm' | 'Ilford';

export interface CatalogSource {
  readonly publisher: string;
  readonly publication: string;
  readonly title: string;
  readonly edition: string;
  readonly url: string;
  readonly copyright: string;
  readonly usedFor: readonly string[];
}

export interface CatalogStock {
  readonly id: string;
  readonly kind: CatalogStockKind;
  readonly name: string;
  readonly brand: CatalogBrand;
  readonly isCinema: boolean;
  readonly recommendedPaper: string | null;
  readonly pairedBy: readonly string[];
  readonly dataVersion: string;
  readonly illuminant: string | null;
  readonly hasFourthLayer: boolean;
  readonly hasLensFilters: boolean;
  readonly hasGrades: boolean;
  readonly hasSpatial: boolean;
  readonly hasGranularity: boolean;
  readonly sources: readonly CatalogSource[];
}

export const APP_VERSION = "0.4.0" as const;

export const CATALOG_STOCKS: readonly CatalogStock[] = [
  {
    "id": "fujichrome-astia-100f",
    "kind": "reversal",
    "name": "Fujichrome Astia 100F",
    "brand": "Fujifilm",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Fuji Photo Film Co., Ltd.",
        "publication": "AF3-149E",
        "title": "FUJICHROME ASTIA 100F Professional [RAP100F]",
        "edition": "2003-11",
        "url": "https://125px.com/docs/film/fuji/astia_100f_datasheet.pdf",
        "copyright": "Fuji Photo Film Co., Ltd.（手册末页 Ref. No. AF3-149E (EIGI-03.11-HB·5-3)）",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      }
    ]
  },
  {
    "id": "fujichrome-provia-100f",
    "kind": "reversal",
    "name": "Fujichrome Provia 100F",
    "brand": "Fujifilm",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Fuji Photo Film Co., Ltd.",
        "publication": "AF3-036E",
        "title": "FUJICHROME PROVIA 100F Professional [RDP III]",
        "edition": "2000-10",
        "url": "https://asset.fujifilm.com/master/emea/files/2020-10/2c27854d5609945fbe7e48afc61f815d/films_provia-100f_datasheet_01.pdf",
        "copyright": "Fuji Photo Film Co., Ltd.（手册末页 Ref. No. AF3-036E (EIGI-00.10-HB·5-4)）",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      }
    ]
  },
  {
    "id": "fujichrome-velvia-50",
    "kind": "reversal",
    "name": "Fujichrome Velvia 50",
    "brand": "Fujifilm",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "FUJIFILM Corporation",
        "publication": "AF3-0221E2",
        "title": "FUJICHROME Velvia 50 Professional [RVP50]",
        "edition": "2007-03",
        "url": "https://125px.com/docs/film/fuji/AF3-0221E2Velvia50PIB.pdf",
        "copyright": "FUJIFILM Corporation（手册末页 Ref. No. AF3-0221E2 (KAMIQ-07.3-FP)）",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      }
    ]
  },
  {
    "id": "fujichrome-velvia-100",
    "kind": "reversal",
    "name": "Fujichrome Velvia 100",
    "brand": "Fujifilm",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Fuji Photo Film Co., Ltd.",
        "publication": "AF3-202E",
        "title": "FUJICHROME Velvia 100 Professional [RVP100]",
        "edition": "2005-02",
        "url": "https://asset.fujifilm.com/master/emea/files/2020-10/2f3c7f90a0b0c6e605e84f98b7d489c2/films_velvia-100_datasheet_01.pdf",
        "copyright": "Fuji Photo Film Co., Ltd.（手册末页 Ref. No. AF3-202E (EIGI-05.2-FG(HB)·5-1)）",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      }
    ]
  },
  {
    "id": "fujicolor-c200",
    "kind": "negative",
    "name": "Fujicolor C200",
    "brand": "Fujifilm",
    "isCinema": false,
    "recommendedPaper": "kodak-endura-premier",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "FUJIFILM Corporation",
        "publication": "AF3-0249E",
        "title": "FUJICOLOR C200",
        "edition": "2017-05",
        "url": "https://asset.fujifilm.com/master/emea/files/2020-10/98c3d5087c253f51c132a5d46059f131/films_c200_datasheet_01.pdf",
        "copyright": "FUJIFILM Corporation（手册上没印 © 行；末页 Ref.No. AF3-0249E（17.05-BX））",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5207t",
        "title": "KODAK VISION3 250D Color Negative Film 5207 / 7207",
        "edition": "2015-07",
        "url": "http://www.wittnercinetec.com/WebRoot/Sage/Shops/WittnerCinetec-Super8-16mm-Film/MediaGallery/PDFs/PDFs_Kodak_16mm/KODAK_VISION3_250D_Color_Negative_Film_5207_7207.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "dye_template",
          "granularity_template"
        ]
      }
    ]
  },
  {
    "id": "fujicolor-ever-beauty-type-ii",
    "kind": "paper",
    "name": "Fujicolor Ever-Beauty Paper Type II",
    "brand": "Fujifilm",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [],
    "dataVersion": "2026-11-26",
    "illuminant": null,
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": false,
    "hasGranularity": false,
    "sources": [
      {
        "publisher": "富士写真フイルム株式会社（Fuji Photo Film Co., Ltd.）",
        "publication": "013AR294A",
        "title": "FUJICOLOR EVER-BEAUTY PAPER TYPE II（フジカラー エバービューティペーパー TYPE II）",
        "edition": "2004-06",
        "url": "https://www.aoyagi-photo.jp/pdf/fujicolor_ever-beauty_paper.pdf",
        "copyright": "富士写真フイルム株式会社（手册上没印 © 行；末页 Ref. No. 013AR294A（営技・04.6））",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density"
        ]
      }
    ]
  },
  {
    "id": "fujicolor-pro-400h",
    "kind": "negative",
    "name": "Fujicolor Pro 400H",
    "brand": "Fujifilm",
    "isCinema": false,
    "recommendedPaper": "kodak-supra-endura",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": true,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Fuji Photo Film Co., Ltd.",
        "publication": "AF3-207U",
        "title": "FUJIFILM PROFESSIONAL DATA GUIDE — FUJICOLOR PRO 400H PROFESSIONAL",
        "edition": "2005-07",
        "url": "https://125px.com/docs/film/fuji/2005_data_guide.pdf",
        "copyright": "© Fuji Photo Film Co., Ltd.",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5207t",
        "title": "KODAK VISION3 250D Color Negative Film 5207 / 7207",
        "edition": "2015-07",
        "url": "http://www.wittnercinetec.com/WebRoot/Sage/Shops/WittnerCinetec-Super8-16mm-Film/MediaGallery/PDFs/PDFs_Kodak_16mm/KODAK_VISION3_250D_Color_Negative_Film_5207_7207.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "dye_template",
          "granularity_template"
        ]
      }
    ]
  },
  {
    "id": "fujicolor-superia-xtra-400",
    "kind": "negative",
    "name": "Fujicolor Superia X-TRA 400",
    "brand": "Fujifilm",
    "isCinema": false,
    "recommendedPaper": "kodak-endura-premier",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": true,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Fuji Photo Film Co., Ltd.",
        "publication": "AF3-207U",
        "title": "FUJIFILM PROFESSIONAL DATA GUIDE — FUJICOLOR SUPERIA X-TRA 400",
        "edition": "2005-07",
        "url": "https://125px.com/docs/film/fuji/2005_data_guide.pdf",
        "copyright": "© Fuji Photo Film Co., Ltd.",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5207t",
        "title": "KODAK VISION3 250D Color Negative Film 5207 / 7207",
        "edition": "2015-07",
        "url": "http://www.wittnercinetec.com/WebRoot/Sage/Shops/WittnerCinetec-Super8-16mm-Film/MediaGallery/PDFs/PDFs_Kodak_16mm/KODAK_VISION3_250D_Color_Negative_Film_5207_7207.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "dye_template",
          "granularity_template"
        ]
      }
    ]
  },
  {
    "id": "fujifilm-eterna-vivid-160",
    "kind": "negative",
    "name": "Fujifilm Eterna Vivid 160",
    "brand": "Fujifilm",
    "isCinema": true,
    "recommendedPaper": "kodak-vision-2383",
    "pairedBy": [],
    "dataVersion": "2026-12-21",
    "illuminant": "blackbody-3200",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "FUJIFILM Corporation",
        "publication": "KB-0701E",
        "title": "FUJICOLOR NEGATIVE FILM ETERNA Vivid 160 (35mm Type 8543 / 16mm Type 8643)",
        "edition": "2007-03",
        "url": "https://cinematography.net/Files-2/vivid160.pdf",
        "copyright": "© 2007 FUJIFILM Corporation",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5207t",
        "title": "KODAK VISION3 250D Color Negative Film 5207 / 7207",
        "edition": "2015-07",
        "url": "http://www.wittnercinetec.com/WebRoot/Sage/Shops/WittnerCinetec-Super8-16mm-Film/MediaGallery/PDFs/PDFs_Kodak_16mm/KODAK_VISION3_250D_Color_Negative_Film_5207_7207.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "dye_template",
          "granularity_template"
        ]
      }
    ]
  },
  {
    "id": "fujifilm-reala-500d",
    "kind": "negative",
    "name": "Fujifilm Reala 500D",
    "brand": "Fujifilm",
    "isCinema": true,
    "recommendedPaper": "kodak-vision-2383",
    "pairedBy": [],
    "dataVersion": "2026-12-21",
    "illuminant": "D55",
    "hasFourthLayer": true,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Fuji Photo Film Co., Ltd.",
        "publication": "KB-111E",
        "title": "FUJICOLOR NEGATIVE FILM REALA 500D (35mm Type 8592 / 16mm Type 8692)",
        "edition": "2001-12",
        "url": "https://www.cinematography.net/Files/F500D_1.pdf",
        "copyright": "© 2001 Fuji Photo Film Co., Ltd.",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5207t",
        "title": "KODAK VISION3 250D Color Negative Film 5207 / 7207",
        "edition": "2015-07",
        "url": "http://www.wittnercinetec.com/WebRoot/Sage/Shops/WittnerCinetec-Super8-16mm-Film/MediaGallery/PDFs/PDFs_Kodak_16mm/KODAK_VISION3_250D_Color_Negative_Film_5207_7207.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "dye_template",
          "granularity_template"
        ]
      }
    ]
  },
  {
    "id": "ilford-multigrade-fb-warmtone",
    "kind": "bw_paper",
    "name": "Ilford Multigrade FB Warmtone",
    "brand": "Ilford",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [
      "kodak-double-x-5222",
      "kodak-t-max-100",
      "kodak-t-max-400",
      "kodak-tri-x-400"
    ],
    "dataVersion": "2026-11-26",
    "illuminant": null,
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": true,
    "hasSpatial": false,
    "hasGranularity": false,
    "sources": [
      {
        "publisher": "HARMAN technology Limited",
        "publication": "MULTIGRADE FB WARMTONE technical information",
        "title": "MULTIGRADE FB WARMTONE",
        "edition": "2013-11",
        "url": "https://www.darkroomdave.com/wp-content/uploads/2018/06/Multigrade_FB_Warmtone_tech_sheet.pdf",
        "copyright": "HARMAN technology Limited（手册上没印 © 行）",
        "usedFor": [
          "characteristic"
        ]
      }
    ]
  },
  {
    "id": "ilford-multigrade-v-rc",
    "kind": "bw_paper",
    "name": "Ilford Multigrade V RC Deluxe",
    "brand": "Ilford",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [
      "kodak-double-x-5222",
      "kodak-t-max-100",
      "kodak-t-max-400",
      "kodak-tri-x-400"
    ],
    "dataVersion": "2026-11-26",
    "illuminant": null,
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": true,
    "hasSpatial": false,
    "hasGranularity": false,
    "sources": [
      {
        "publisher": "HARMAN technology Limited",
        "publication": "MULTIGRADE RC PAPERS technical information",
        "title": "MULTIGRADE RC PAPERS",
        "edition": "2020-10",
        "url": "https://www.ilfordphoto.com/wp/wp-content/uploads/2021/01/MULTIGRADE-RC-Papers-J20.pdf",
        "copyright": "HARMAN technology Limited（手册上没印 © 行；页脚 Oct 2020）",
        "usedFor": [
          "characteristic"
        ]
      }
    ]
  },
  {
    "id": "kodak-double-x-5222",
    "kind": "bw_negative",
    "name": "Kodak Eastman Double-X 5222",
    "brand": "Kodak",
    "isCinema": true,
    "recommendedPaper": "ilford-multigrade-v-rc",
    "pairedBy": [],
    "dataVersion": "2026-12-21",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": true,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5222",
        "title": "EASTMAN DOUBLE-X Negative Film 5222/7222",
        "edition": "2015-07",
        "url": "https://125px.com/docs/motionpicture/kodak_2018/5222_ti0299.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "mtf",
          "granularity"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 8 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 8",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Basic-Color-Filters-w2-8.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 21 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 21",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Special-Dye-Color-Filters-W2-21.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 25 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 25",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Basic-Color-Filters-W2-25.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 58 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 58",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Basic-Color-Filters-W2-58.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      }
    ]
  },
  {
    "id": "kodak-ektachrome-e100",
    "kind": "reversal",
    "name": "Kodak Ektachrome E100",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "E-4000",
        "title": "KODAK PROFESSIONAL EKTACHROME Film E100",
        "edition": "2018-08",
        "url": "https://business.kodakmoments.com/sites/default/files/files/products/e4000_ektachrome_100.pdf",
        "copyright": "© 2018 Kodak Alaris Inc.",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      }
    ]
  },
  {
    "id": "kodak-ektachrome-e100vs",
    "kind": "reversal",
    "name": "Kodak Ektachrome E100VS",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Eastman Kodak Company",
        "publication": "E-163",
        "title": "KODAK PROFESSIONAL EKTACHROME Film E100VS",
        "edition": "2005-09",
        "url": "https://125px.com/docs/film/kodak/e163-Ektachrome_E100VS.pdf",
        "copyright": "© Eastman Kodak Company, 2003（Minor Revision 9-05）",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      }
    ]
  },
  {
    "id": "kodak-ektar-100",
    "kind": "negative",
    "name": "Kodak Ektar 100",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": "kodak-endura-premier",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "E-4046",
        "title": "KODAK PROFESSIONAL EKTAR 100 Film",
        "edition": "2025-01",
        "url": "https://www.kodakprofessional.com/sites/default/files/2025-07/e4046.pdf",
        "copyright": "© 2025 Kodak Alaris Inc.",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5207t",
        "title": "KODAK VISION3 250D Color Negative Film 5207 / 7207",
        "edition": "2015-07",
        "url": "http://www.wittnercinetec.com/WebRoot/Sage/Shops/WittnerCinetec-Super8-16mm-Film/MediaGallery/PDFs/PDFs_Kodak_16mm/KODAK_VISION3_250D_Color_Negative_Film_5207_7207.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "dye_template",
          "granularity_template"
        ]
      }
    ]
  },
  {
    "id": "kodak-endura-premier",
    "kind": "paper",
    "name": "Kodak Endura Premier",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [
      "fujicolor-c200",
      "fujicolor-superia-xtra-400",
      "kodak-ektar-100",
      "kodak-gold-200",
      "kodak-pro-image-100",
      "kodak-ultramax-400"
    ],
    "dataVersion": "2026-11-24",
    "illuminant": null,
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": false,
    "hasGranularity": false,
    "sources": [
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "E-4070",
        "title": "KODAK PROFESSIONAL ENDURA Premier Paper",
        "edition": "2017-12",
        "url": "https://business.kodakmoments.com/sites/default/files/files/products/e4070.pdf",
        "copyright": "© 2017 Kodak Alaris Inc.",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density"
        ]
      }
    ]
  },
  {
    "id": "kodak-gold-200",
    "kind": "negative",
    "name": "Kodak Gold 200",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": "kodak-endura-premier",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "E-7022",
        "title": "KODAK GOLD 200 Film",
        "edition": "2016-02",
        "url": "https://125px.com/docs/film/kodak/E7022_Gold_200-2016.pdf",
        "copyright": "© 2016 Kodak Alaris Inc.",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5207t",
        "title": "KODAK VISION3 250D Color Negative Film 5207 / 7207",
        "edition": "2015-07",
        "url": "http://www.wittnercinetec.com/WebRoot/Sage/Shops/WittnerCinetec-Super8-16mm-Film/MediaGallery/PDFs/PDFs_Kodak_16mm/KODAK_VISION3_250D_Color_Negative_Film_5207_7207.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "dye_template",
          "granularity_template"
        ]
      },
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "E-4051",
        "title": "KODAK PROFESSIONAL PORTRA 160 Film",
        "edition": "2025-01",
        "url": "https://www.kodakprofessional.com/sites/default/files/2025-07/e4051.pdf",
        "copyright": "© 2025 Kodak Alaris Inc.",
        "usedFor": [
          "mtf_template"
        ]
      }
    ]
  },
  {
    "id": "kodak-kodachrome-64",
    "kind": "reversal",
    "name": "Kodak Kodachrome 64",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Eastman Kodak Company",
        "publication": "E-88",
        "title": "KODACHROME 64 Film",
        "edition": "2009-06",
        "url": "https://125px.com/docs/film/kodak/e88-2009_06.pdf",
        "copyright": "© Eastman Kodak Company, 2005（June 2009）",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      }
    ]
  },
  {
    "id": "kodak-portra-160",
    "kind": "negative",
    "name": "Kodak Portra 160",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": "kodak-supra-endura",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "E-4051",
        "title": "KODAK PROFESSIONAL PORTRA 160 Film",
        "edition": "2025-01",
        "url": "https://www.kodakprofessional.com/sites/default/files/2025-07/e4051.pdf",
        "copyright": "© 2025 Kodak Alaris Inc.",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5207t",
        "title": "KODAK VISION3 250D Color Negative Film 5207 / 7207",
        "edition": "2015-07",
        "url": "http://www.wittnercinetec.com/WebRoot/Sage/Shops/WittnerCinetec-Super8-16mm-Film/MediaGallery/PDFs/PDFs_Kodak_16mm/KODAK_VISION3_250D_Color_Negative_Film_5207_7207.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "dye_template",
          "granularity_template"
        ]
      }
    ]
  },
  {
    "id": "kodak-portra-400",
    "kind": "negative",
    "name": "Kodak Portra 400",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": "kodak-supra-endura",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "E-4050",
        "title": "KODAK PROFESSIONAL PORTRA 400 Film",
        "edition": "2025-01",
        "url": "https://www.kodakprofessional.com/sites/default/files/2025-07/e4050.pdf",
        "copyright": "© 2025 Kodak Alaris Inc.",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5207t",
        "title": "KODAK VISION3 250D Color Negative Film 5207 / 7207",
        "edition": "2015-07",
        "url": "http://www.wittnercinetec.com/WebRoot/Sage/Shops/WittnerCinetec-Super8-16mm-Film/MediaGallery/PDFs/PDFs_Kodak_16mm/KODAK_VISION3_250D_Color_Negative_Film_5207_7207.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "dye_template",
          "granularity_template"
        ]
      }
    ]
  },
  {
    "id": "kodak-portra-endura",
    "kind": "paper",
    "name": "Kodak Portra Endura",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [],
    "dataVersion": "2026-11-24",
    "illuminant": null,
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": false,
    "hasGranularity": false,
    "sources": [
      {
        "publisher": "Eastman Kodak Company",
        "publication": "E-4021",
        "title": "KODAK PROFESSIONAL PORTRA ENDURA Paper and KODAK PROFESSIONAL SUPRA ENDURA Paper",
        "edition": "2008-09",
        "url": "https://125px.com/docs/paper/kodak/e4021.pdf",
        "copyright": "© Eastman Kodak Company, 2008",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density"
        ]
      }
    ]
  },
  {
    "id": "kodak-pro-image-100",
    "kind": "negative",
    "name": "Kodak Pro Image 100",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": "kodak-endura-premier",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Eastman Kodak Company",
        "publication": "E-4L",
        "title": "KODAK PROFESSIONAL PRO IMAGE 100 Color Negative Film",
        "edition": "1997-07",
        "url": "https://web.archive.org/web/20160508203549id_/http://www.kodak.com:80/global/en/professional/support/techPubs/e4L/e4L.pdf",
        "copyright": "© Eastman Kodak Company, 1997",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5207t",
        "title": "KODAK VISION3 250D Color Negative Film 5207 / 7207",
        "edition": "2015-07",
        "url": "http://www.wittnercinetec.com/WebRoot/Sage/Shops/WittnerCinetec-Super8-16mm-Film/MediaGallery/PDFs/PDFs_Kodak_16mm/KODAK_VISION3_250D_Color_Negative_Film_5207_7207.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "dye_template",
          "granularity_template"
        ]
      },
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "E-4051",
        "title": "KODAK PROFESSIONAL PORTRA 160 Film",
        "edition": "2025-01",
        "url": "https://www.kodakprofessional.com/sites/default/files/2025-07/e4051.pdf",
        "copyright": "© 2025 Kodak Alaris Inc.",
        "usedFor": [
          "mtf_template"
        ]
      }
    ]
  },
  {
    "id": "kodak-supra-endura",
    "kind": "paper",
    "name": "Kodak Supra Endura",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [
      "fujicolor-pro-400h",
      "kodak-portra-160",
      "kodak-portra-400"
    ],
    "dataVersion": "2026-11-26",
    "illuminant": null,
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": false,
    "hasGranularity": false,
    "sources": [
      {
        "publisher": "Eastman Kodak Company",
        "publication": "E-4021",
        "title": "KODAK PROFESSIONAL PORTRA ENDURA Paper and KODAK PROFESSIONAL SUPRA ENDURA Paper",
        "edition": "2008-09",
        "url": "https://125px.com/docs/paper/kodak/e4021.pdf",
        "copyright": "© Eastman Kodak Company, 2008",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density"
        ]
      }
    ]
  },
  {
    "id": "kodak-t-max-100",
    "kind": "bw_negative",
    "name": "Kodak T-Max 100",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": "ilford-multigrade-v-rc",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": true,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "F-4016",
        "title": "KODAK PROFESSIONAL T-MAX 100 Film",
        "edition": "2018-06",
        "url": "https://www.kodakprofessional.com/sites/default/files/wysiwyg/pro/resources/f4016_TMax_100.pdf",
        "copyright": "© 2016 Kodak Alaris Inc.（Revised 6-18）",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "mtf",
          "granularity"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 8 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 8",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Basic-Color-Filters-w2-8.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 21 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 21",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Special-Dye-Color-Filters-W2-21.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 25 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 25",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Basic-Color-Filters-W2-25.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 58 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 58",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Basic-Color-Filters-W2-58.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      }
    ]
  },
  {
    "id": "kodak-t-max-400",
    "kind": "bw_negative",
    "name": "Kodak T-Max 400",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": "ilford-multigrade-v-rc",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": true,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "F-4043",
        "title": "KODAK PROFESSIONAL T-MAX 400 Film",
        "edition": "2016-02",
        "url": "https://business.kodakmoments.com/sites/default/files/files/resources/f4043_TMax_400.pdf",
        "copyright": "© 2016 Kodak Alaris Inc.",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "mtf",
          "granularity"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 8 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 8",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Basic-Color-Filters-w2-8.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 21 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 21",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Special-Dye-Color-Filters-W2-21.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 25 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 25",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Basic-Color-Filters-W2-25.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 58 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 58",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Basic-Color-Filters-W2-58.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      }
    ]
  },
  {
    "id": "kodak-tri-x-400",
    "kind": "bw_negative",
    "name": "Kodak Tri-X 400",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": "ilford-multigrade-v-rc",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": true,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "F-4017",
        "title": "KODAK PROFESSIONAL TRI-X 320 and 400 Films",
        "edition": "2021-10",
        "url": "https://kodakprofessional.com/sites/default/files/wysiwyg/film/f4017_trix_320400.pdf",
        "copyright": "© 2021 Kodak Alaris Inc.",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "mtf",
          "granularity"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 8 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 8",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Basic-Color-Filters-w2-8.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 21 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 21",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Special-Dye-Color-Filters-W2-21.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 25 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 25",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Basic-Color-Filters-W2-25.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "KODAK WRATTEN 2 Optical Filter / 58 spectral curve",
        "title": "KODAK WRATTEN 2 Optical Filter / 58",
        "edition": "下载于 2026-11-26（文件上没印日期）",
        "url": "https://www.kodak.com/content/products-brochures/Film/Basic-Color-Filters-W2-58.pdf",
        "copyright": "Eastman Kodak Company（曲线页上没印 © 行）",
        "usedFor": [
          "lens_filter"
        ]
      }
    ]
  },
  {
    "id": "kodak-ultra-endura",
    "kind": "paper",
    "name": "Kodak Ultra Endura",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": null,
    "pairedBy": [],
    "dataVersion": "2026-11-26",
    "illuminant": null,
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": false,
    "hasGranularity": false,
    "sources": [
      {
        "publisher": "Eastman Kodak Company",
        "publication": "E-4020",
        "title": "KODAK PROFESSIONAL ULTRA ENDURA Paper",
        "edition": "2008-09",
        "url": "https://125px.com/docs/paper/kodak/e4020-2.pdf",
        "copyright": "© Eastman Kodak Company, 2008",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density"
        ]
      }
    ]
  },
  {
    "id": "kodak-ultramax-400",
    "kind": "negative",
    "name": "Kodak UltraMax 400",
    "brand": "Kodak",
    "isCinema": false,
    "recommendedPaper": "kodak-endura-premier",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "E-7023",
        "title": "KODAK ULTRA MAX 400 Film",
        "edition": "2016-02",
        "url": "https://125px.com/docs/film/kodak/E7023_max_400-2016.pdf",
        "copyright": "© 2016 Kodak Alaris Inc.",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5207t",
        "title": "KODAK VISION3 250D Color Negative Film 5207 / 7207",
        "edition": "2015-07",
        "url": "http://www.wittnercinetec.com/WebRoot/Sage/Shops/WittnerCinetec-Super8-16mm-Film/MediaGallery/PDFs/PDFs_Kodak_16mm/KODAK_VISION3_250D_Color_Negative_Film_5207_7207.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "dye_template",
          "granularity_template"
        ]
      },
      {
        "publisher": "Kodak Alaris Inc.",
        "publication": "E-4050",
        "title": "KODAK PROFESSIONAL PORTRA 400 Film",
        "edition": "2025-01",
        "url": "https://www.kodakprofessional.com/sites/default/files/2025-07/e4050.pdf",
        "copyright": "© 2025 Kodak Alaris Inc.",
        "usedFor": [
          "mtf_template"
        ]
      }
    ]
  },
  {
    "id": "kodak-vision3-50d",
    "kind": "negative",
    "name": "Kodak VISION3 50D",
    "brand": "Kodak",
    "isCinema": true,
    "recommendedPaper": "kodak-vision-2383",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "D55",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5203t",
        "title": "KODAK VISION3 50D Color Negative Film 5203 / 7203",
        "edition": "2015-07",
        "url": "https://www.kodak.com/content/products-brochures/Film/VISION3-50D-Color-Negative-Film-7203-TECHNICAL-DATA.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "granularity"
        ]
      },
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5207t",
        "title": "KODAK VISION3 250D Color Negative Film 5207 / 7207",
        "edition": "2015-07",
        "url": "http://www.wittnercinetec.com/WebRoot/Sage/Shops/WittnerCinetec-Super8-16mm-Film/MediaGallery/PDFs/PDFs_Kodak_16mm/KODAK_VISION3_250D_Color_Negative_Film_5207_7207.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "mtf_template"
        ]
      }
    ]
  },
  {
    "id": "kodak-vision3-200t",
    "kind": "negative",
    "name": "Kodak VISION3 200T",
    "brand": "Kodak",
    "isCinema": true,
    "recommendedPaper": "kodak-vision-2383",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "blackbody-3200",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5213t",
        "title": "KODAK VISION3 200T Color Negative Film 5213 / 7213",
        "edition": "2015-07",
        "url": "https://www.kodak.com/content/products-brochures/Film/VISION-200T-Sellsheet_US_4PG-EN.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf",
          "granularity"
        ]
      }
    ]
  },
  {
    "id": "kodak-vision3-500t",
    "kind": "negative",
    "name": "Kodak VISION3 500T",
    "brand": "Kodak",
    "isCinema": true,
    "recommendedPaper": "kodak-vision-2383",
    "pairedBy": [],
    "dataVersion": "2026-12-05",
    "illuminant": "blackbody-3200",
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": true,
    "hasGranularity": true,
    "sources": [
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-5219t",
        "title": "KODAK VISION3 500T Color Negative Film 5219 / 7219",
        "edition": "2015-07",
        "url": "https://www.kodak.com/content/products-brochures/Film/VISION3-500T-Color-Negative-Film-7219-TECHNICAL-DATA.pdf",
        "copyright": "© Eastman Kodak Company, 2015",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density",
          "mtf",
          "granularity"
        ]
      }
    ]
  },
  {
    "id": "kodak-vision-2383",
    "kind": "print_film",
    "name": "Kodak VISION 2383",
    "brand": "Kodak",
    "isCinema": true,
    "recommendedPaper": null,
    "pairedBy": [
      "fujifilm-eterna-vivid-160",
      "fujifilm-reala-500d",
      "kodak-vision3-50d",
      "kodak-vision3-200t",
      "kodak-vision3-500t"
    ],
    "dataVersion": "2026-11-24",
    "illuminant": null,
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": false,
    "hasGranularity": false,
    "sources": [
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-2383",
        "title": "KODAK VISION Color Print Film 2383 / 3383",
        "edition": "2022-03",
        "url": "https://www.kodak.com/content/products-brochures/Film/VISION-2383-Technical-Data.pdf",
        "copyright": "© 2022 EASTMAN KODAK COMPANY",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density"
        ]
      }
    ]
  },
  {
    "id": "kodak-vision-premier-2393",
    "kind": "print_film",
    "name": "Kodak VISION Premier 2393",
    "brand": "Kodak",
    "isCinema": true,
    "recommendedPaper": null,
    "pairedBy": [],
    "dataVersion": "2026-12-21",
    "illuminant": null,
    "hasFourthLayer": false,
    "hasLensFilters": false,
    "hasGrades": false,
    "hasSpatial": false,
    "hasGranularity": false,
    "sources": [
      {
        "publisher": "Eastman Kodak Company",
        "publication": "H-1-2393t",
        "title": "KODAK VISION Premier Color Print Film / 2393",
        "edition": "1998-09",
        "url": "https://125px.com/docs/motionpicture/kodak/lab/lab_h12393t.pdf",
        "copyright": "© Eastman Kodak Company, 1998",
        "usedFor": [
          "characteristic",
          "spectral_sensitivity",
          "spectral_dye_density"
        ]
      }
    ]
  }
] as const;

export const CATALOG_BY_ID: ReadonlyMap<string, CatalogStock> = new Map(
  CATALOG_STOCKS.map((stock) => [stock.id, stock]),
);

export const CATALOG_GROUPS = {
  negatives: CATALOG_STOCKS.filter((s) => s.kind === 'negative'),
  reversals: CATALOG_STOCKS.filter((s) => s.kind === 'reversal'),
  bwNegatives: CATALOG_STOCKS.filter((s) => s.kind === 'bw_negative'),
  papers: CATALOG_STOCKS.filter((s) => s.kind === 'paper'),
  printFilms: CATALOG_STOCKS.filter((s) => s.kind === 'print_film'),
  bwPapers: CATALOG_STOCKS.filter((s) => s.kind === 'bw_paper'),
  allPapersAndPrint: CATALOG_STOCKS.filter(
    (s) => s.kind === 'paper' || s.kind === 'print_film' || s.kind === 'bw_paper',
  ),
} as const;
