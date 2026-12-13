use super::Composition;
use crate::border;
use crate::edit::{Border, BorderStyle};
use crate::pipeline::{RenderGeometry, Size};

const EPS: f64 = 1e-8;

#[test]
fn reset_and_four_turns_preserve_the_upright_source() {
    let mut state = Composition::default();
    let size = Size::new(5, 3);
    let expected = [[0.5, 0.5], [0.5, 2.5], [4.5, 2.5], [4.5, 0.5]];
    for (q, corner) in expected.into_iter().enumerate() {
        let layout = state.layout(size).unwrap();
        assert_eq!(
            layout.image_size,
            if q % 2 == 0 { size } else { Size::new(3, 5) }
        );
        assert_eq!(layout.image_to_source([0.5, 0.5]), corner);
        assert_eq!(layout.source_to_image(corner), [0.5, 0.5]);
        state.rotate_clockwise();
    }
    assert_eq!(state, Composition::default());
}

#[test]
fn asymmetric_crop_has_no_half_pixel_shift_or_extra_rotation() {
    let mut state = Composition {
        crop: [0.1, 0.25, 0.8, 0.75],
        aspect: Some(Size::new(1, 1)),
        ..Default::default()
    };
    for _ in 0..4 {
        let size = Size::new(10, 8);
        let normal = state.layout(size).unwrap();
        assert_eq!(normal.image_size, Size::new(4, 4));
        assert_eq!(normal.image_to_source([2.0, 2.0]), [4.0, 4.0]);
        state.flip_horizontal();
        let flipped = state.layout(size).unwrap();
        assert_eq!(
            flipped.image_to_source([0.5, 1.5]),
            normal.image_to_source([3.5, 1.5])
        );
        state.flip_horizontal();
        assert_eq!(state.layout(size).unwrap(), normal);
        state.rotate_clockwise();
    }
}

#[test]
fn ratios_and_portrait_toggle_use_the_output_axes() {
    for (rw, rh) in [(1, 1), (3, 2), (4, 3), (4, 5), (16, 9), (65, 24)] {
        let mut state = Composition {
            aspect: Some(Size::new(rw, rh)),
            ..Default::default()
        };
        let source = Size::new(8064, 6048);
        let image = state.layout(source).unwrap().image_size;
        assert!(image.width == source.width || image.height == source.height);
        assert!((image.width * rh).abs_diff(image.height * rw) < rw.max(rh));
        state.rotate_clockwise();
        assert_eq!(
            state.layout(source).unwrap().image_size,
            Size::new(image.height, image.width)
        );
    }
}

#[test]
fn tilted_corners_stay_in_crop_and_mapping_round_trips() {
    for angle in [-45.0, -11.2, 0.0, 0.01, 32.0, 45.0] {
        let mut state = Composition {
            crop: [0.25, 0.125, 0.75, 0.875],
            aspect: Some(Size::new(65, 24)),
            straighten_degrees: angle,
            ..Default::default()
        };
        let start = state;
        let source = Size::new(6048, 8064);
        for _ in 0..4 {
            let layout = state.layout(source).unwrap();
            let w = f64::from(layout.image_size.width);
            let h = f64::from(layout.image_size.height);
            state.flip_horizontal();
            let flipped = state.layout(source).unwrap();
            assert_eq!(flipped.image_size, layout.image_size);
            for p in [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h], [0.5, 0.5]] {
                let [x, y] = layout.image_to_source(p);
                assert!((1512.0 - EPS..=4536.0 + EPS).contains(&x));
                assert!((1008.0 - EPS..=7056.0 + EPS).contains(&y));
                let mirror = flipped.image_to_source([w - p[0], p[1]]);
                let back = layout.source_to_image([x, y]);
                for i in 0..2 {
                    assert!((back[i] - p[i]).abs() < EPS);
                    assert!((mirror[i] - [x, y][i]).abs() < EPS);
                }
            }
            state.flip_horizontal();
            state.rotate_clockwise();
        }
        assert_eq!(state, start);
    }
}

#[test]
fn border_and_scaled_region_refer_to_the_same_source_point() {
    let layout = Composition {
        quarter_turns: 1,
        ..Default::default()
    }
    .layout(Size::new(4000, 3000))
    .unwrap();
    let frame = border::compute_layout(
        layout.image_size,
        &Border {
            style: BorderStyle::StripSuper16,
            ..Default::default()
        },
    );
    assert_eq!(frame.intersect_photo([0, 0], Size::new(1, 1)), None);
    let [x, y] = frame.image_offset;
    let (point, _) = frame
        .intersect_photo([x + 200, y + 400], Size::new(512, 512))
        .unwrap();
    let preview = RenderGeometry {
        source: layout.image_size,
        size: Size::new(1500, 2000),
        tile_origin: [100, 200],
        tile_size: Some(Size::new(256, 256)),
    };
    let [px, py, ..] = preview.source_rect();
    assert_eq!(point.map(f64::from), [px, py]);
    assert_eq!(layout.image_to_source([px, py]), [400.0, 2800.0]);
}

#[test]
fn invalid_geometry_cannot_create_empty_or_out_of_bounds_output() {
    let full = Composition::default();
    assert!(full.layout(Size::new(0, 1)).is_none());
    for state in [
        Composition {
            crop: [0.2, 0.0, 0.1, 1.0],
            ..full
        },
        Composition {
            crop: [0.0, 0.0, 1.0, 1.1],
            ..full
        },
        Composition {
            crop: [0.0, f64::NAN, 1.0, 1.0],
            ..full
        },
        Composition {
            crop: [0.0, 0.0, 0.001, 1.0],
            ..full
        },
        Composition {
            quarter_turns: 4,
            ..full
        },
        Composition {
            straighten_degrees: f64::INFINITY,
            ..full
        },
        Composition {
            aspect: Some(Size::new(1, 0)),
            ..full
        },
        Composition {
            aspect: Some(Size::new(65, 1)),
            ..full
        },
    ] {
        assert!(state.layout(Size::new(10, 10)).is_none());
    }
}
