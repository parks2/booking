//! 기본 틀 3종 (AdminBarcode 목업 ①②③, 640×960). 어드민 초안의 출발점이자 개발용 시드
use crate::{BarcodeFormat, Layout, Template};
use serde_json::{json, Value};

pub const PRESETS: [&str; 3] = ["image_top", "brand_color", "image_full"];
const PRIMARY: &str = "#0E7C66";
const MUTED: &str = "#5C5852";

fn band() -> [Value; 2] {
    [
        json!({"type": "rect", "x": 0, "y": 920, "w": 640, "h": 40, "color": PRIMARY}),
        json!({"type": "logo", "x": 40, "y": 924, "w": 300, "h": 32}),
    ]
}

/// 기본 틀의 레이아웃 JSON (`mms_image_template_versions.layout`와 같은 모양)
pub fn preset_json(name: &str) -> Option<Value> {
    let guide = "매장 직원에게 이 화면을 보여 주세요";
    let v = match name {
        // ① 상품 이미지 위
        "image_top" => {
            let mut els = vec![
                json!({"type": "product_image", "x": 0, "y": 0, "w": 640, "h": 400}),
                json!({"type": "text", "x": 40, "y": 420, "w": 560, "h": 36, "value": "{brand}", "size": 24, "minSize": 18, "color": MUTED}),
                json!({"type": "text", "x": 40, "y": 458, "w": 560, "h": 52, "value": "{display_name}", "size": 34, "minSize": 24, "bold": true}),
                json!({"type": "barcode", "x": 40, "y": 526, "w": 560, "h": 190}),
                json!({"type": "coupon_code", "x": 40, "y": 724, "w": 560, "h": 56, "size": 40}),
                json!({"type": "text", "x": 40, "y": 786, "w": 560, "h": 36, "value": "유효기간 ~{valid_until}", "size": 24, "minSize": 18, "align": "center"}),
                json!({"type": "text", "x": 40, "y": 824, "w": 560, "h": 34, "value": "{usage_place}", "size": 22, "minSize": 16, "color": MUTED, "align": "center"}),
                json!({"type": "text", "x": 40, "y": 866, "w": 560, "h": 34, "value": guide, "size": 22, "minSize": 16, "color": MUTED, "align": "center"}),
            ];
            els.extend(band());
            json!({"background": "#FFFFFF", "elements": els})
        }
        // ② 브랜드 색 (상품 이미지 없이)
        "brand_color" => json!({"background": "#FFFFFF", "elements": [
            {"type": "rect", "x": 0, "y": 0, "w": 640, "h": 300, "color": PRIMARY},
            {"type": "logo", "x": 40, "y": 36, "w": 300, "h": 34},
            {"type": "text", "x": 40, "y": 120, "w": 560, "h": 40, "value": "{brand}", "size": 26, "minSize": 18, "color": "#E3F2EE"},
            {"type": "text", "x": 40, "y": 168, "w": 560, "h": 96, "value": "{display_name}", "size": 40, "minSize": 26, "bold": true, "color": "#FFFFFF"},
            {"type": "barcode", "x": 40, "y": 340, "w": 560, "h": 230},
            {"type": "coupon_code", "x": 40, "y": 586, "w": 560, "h": 60, "size": 44},
            {"type": "text", "x": 40, "y": 664, "w": 560, "h": 40, "value": "유효기간 ~{valid_until}", "size": 26, "minSize": 18, "align": "center"},
            {"type": "text", "x": 40, "y": 712, "w": 560, "h": 36, "value": "{usage_place}", "size": 22, "minSize": 16, "color": MUTED, "align": "center"},
            {"type": "text", "x": 40, "y": 860, "w": 560, "h": 36, "value": guide, "size": 22, "minSize": 16, "color": MUTED, "align": "center"}
        ]}),
        // ③ 상품 이미지 크게
        "image_full" => {
            let mut els = vec![
                json!({"type": "product_image", "x": 0, "y": 0, "w": 640, "h": 540}),
                json!({"type": "text", "x": 40, "y": 552, "w": 560, "h": 48, "value": "{display_name}", "size": 32, "minSize": 22, "bold": true}),
                json!({"type": "barcode", "x": 40, "y": 608, "w": 560, "h": 170}),
                json!({"type": "coupon_code", "x": 40, "y": 784, "w": 560, "h": 52, "size": 38}),
                json!({"type": "text", "x": 40, "y": 840, "w": 560, "h": 34, "value": "유효기간 ~{valid_until}", "size": 22, "minSize": 16, "align": "center"}),
                json!({"type": "text", "x": 40, "y": 876, "w": 560, "h": 34, "value": "{usage_place}", "size": 20, "minSize": 14, "color": MUTED, "align": "center"}),
            ];
            els.extend(band());
            json!({"background": "#FFFFFF", "elements": els})
        }
        _ => return None,
    };
    Some(v)
}

pub fn preset(name: &str, barcode_format: BarcodeFormat) -> Option<Template> {
    let layout: Layout = serde_json::from_value(preset_json(name)?).ok()?;
    Some(Template {
        canvas_w: 640,
        canvas_h: 960,
        barcode_format,
        layout,
    })
}
