use super::*;

fn vars(code: &str) -> Vars {
    Vars {
        brand: "속초 서핑 스쿨".into(),
        display_name: "서핑 입문 강습 2시간 (장비 포함)".into(),
        coupon_code: code.into(),
        valid_until: "2027.03.18".into(),
        usage_place: "속초 서핑 스쿨 본점 (강원 속초시)".into(),
        service_name: "여기선물".into(),
    }
}

/// 합성한 JPG를 다시 읽어 바코드를 스캔한다 (게시 전 "스캔 확인"을 테스트로)
fn scan(jpg: &[u8], fmt: rxing::BarcodeFormat) -> String {
    let img = image::load_from_memory(jpg).unwrap().to_luma8();
    let (w, h) = img.dimensions();
    let r = rxing::helpers::detect_in_luma(img.into_raw(), w, h, Some(fmt))
        .expect("바코드를 읽지 못함");
    r.getText().to_string()
}

#[test]
fn every_preset_renders_and_scans() {
    for name in PRESETS {
        for (fmt, rx) in [
            (BarcodeFormat::Code128, rxing::BarcodeFormat::CODE_128),
            (BarcodeFormat::Qr, rxing::BarcodeFormat::QR_CODE),
        ] {
            let t = preset(name, fmt).unwrap();
            check(&t).unwrap_or_else(|e| panic!("{name} {fmt:?}: {e}"));
            for code in ["123456789012", "9180123456789012", "ABC12345XYZ"] {
                let r =
                    render(&t, &vars(code), None).unwrap_or_else(|e| panic!("{name} {code}: {e}"));
                assert!(
                    r.jpg.len() <= MAX_JPG_BYTES,
                    "{name}: {}바이트",
                    r.jpg.len()
                );
                assert_eq!((r.width, r.height), (640, 960));
                assert_eq!(scan(&r.jpg, rx), code, "{name} {fmt:?}");
            }
        }
    }
}

#[test]
fn product_image_is_cover_fitted() {
    // 가로로 긴 빨간 이미지 → 상품 이미지 칸이 빨갛게 채워진다
    let src = RgbImage::from_pixel(1200, 300, Rgb([200, 20, 20]));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgb8(src)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let t = preset("image_top", BarcodeFormat::Code128).unwrap();
    let r = render(&t, &vars("123456789012"), Some(&png)).unwrap();
    let out = image::load_from_memory(&r.jpg).unwrap().to_rgb8();
    for (x, y) in [(5, 5), (320, 200), (634, 394)] {
        let p = out.get_pixel(x, y).0;
        assert!(p[0] > 150 && p[1] < 80, "({x},{y}) = {p:?}");
    }
    assert_eq!(scan(&r.jpg, rxing::BarcodeFormat::CODE_128), "123456789012");
    // 깨진 이미지는 오류
    assert!(matches!(
        render(&t, &vars("123456789012"), Some(b"not an image")),
        Err(RenderError::Image(_))
    ));
}

#[test]
fn layout_checks() {
    let base = preset("brand_color", BarcodeFormat::Code128).unwrap();
    let with = |f: &dyn Fn(&mut Vec<Element>)| {
        let mut t = base.clone();
        f(&mut t.layout.elements);
        check(&t)
    };
    // 필수 칸
    assert_eq!(
        with(&|e| e.retain(|x| x.kind() != "coupon_code")),
        Err(RenderError::MissingElement("coupon_code"))
    );
    // 바코드가 좁으면 (막대 2px 미만)
    let narrow = with(&|e| {
        for x in e.iter_mut() {
            if let Element::Barcode { w, .. } = x {
                *w = 200;
            }
        }
    });
    assert_eq!(narrow.unwrap_err().code(), "BARCODE_TOO_SMALL");
    // 낮으면
    let low = with(&|e| {
        for x in e.iter_mut() {
            if let Element::Barcode { h, .. } = x {
                *h = 60;
            }
        }
    });
    assert_eq!(low.unwrap_err().code(), "BARCODE_TOO_SMALL");
    // 겹침 (색 띠는 괜찮다)
    let overlap = with(&|e| {
        e.push(Element::Text {
            x: 100,
            y: 400,
            w: 200,
            h: 40,
            value: "고정".into(),
            size: 20.0,
            min_size: None,
            bold: false,
            color: "#000000".into(),
            align: Align::Left,
        })
    });
    assert_eq!(overlap, Err(RenderError::ElementOverlap("text")));
    // 캔버스 밖
    let out = with(&|e| {
        for x in e.iter_mut() {
            if let Element::Barcode { x, .. } = x {
                *x = 400;
            }
        }
    });
    assert_eq!(out, Err(RenderError::OutOfCanvas("barcode")));
    // 아주 긴 쿠폰번호는 발송 때 다시 검사해서 막는다
    let long = "1".repeat(60);
    assert_eq!(
        render(&base, &vars(&long), None).unwrap_err().code(),
        "BARCODE_TOO_SMALL"
    );
    assert_eq!(
        render(&base, &vars("쿠폰"), None).unwrap_err(),
        RenderError::InvalidCode
    );
}

#[test]
fn long_text_shrinks_then_ellipsizes() {
    let (sz, s) = fit_text(true, 34.0, 24.0, 560.0, "카페라떼");
    assert_eq!((sz, s.as_str()), (34.0, "카페라떼"));
    let long = "아주 긴 제휴 상품명이 들어가는 경우를 위한 테스트 문구입니다 정말 길어요 정말로";
    let (sz, s) = fit_text(true, 34.0, 24.0, 560.0, long);
    assert_eq!(sz, 24.0);
    assert!(
        s.ends_with('…') && s.chars().count() < long.chars().count(),
        "{s}"
    );
}

#[test]
fn helpers() {
    assert_eq!(group_code("123456789012"), "1234 5678 9012");
    assert_eq!(group_code("12345"), "1234 5");
    assert_eq!(parse_color("#0E7C66"), Rgb([14, 124, 102]));
    // 레이아웃 JSON 왕복 (DB jsonb 그대로)
    let v = preset_json("image_top").unwrap();
    let l = Layout::from_json(&v).unwrap();
    assert_eq!(
        serde_json::to_value(&l).unwrap()["elements"][0]["type"],
        "product_image"
    );
}
