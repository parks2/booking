//! 개발용 미리보기: 기본 틀 3종 × 형식으로 JPG를 만든다 (어드민 미리보기 API가 생기기 전 확인용)
//! cargo run -p mms_render --example preview -- <출력 폴더> [쿠폰번호]
use mms_render::{preset, render, BarcodeFormat, Vars, PRESETS};

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().unwrap_or_else(|| ".".into());
    let code = args.next().unwrap_or_else(|| "123456789012".into());
    let vars = Vars {
        brand: "OO카페".into(),
        display_name: "OO카페 카페라떼 Tall".into(),
        coupon_code: code,
        valid_until: "2027.03.17".into(),
        usage_place: "전국 OO카페 매장 (일부 특수매장 제외)".into(),
        service_name: "여기선물".into(),
    };
    for name in PRESETS {
        for (fmt, tag) in [
            (BarcodeFormat::Code128, "code128"),
            (BarcodeFormat::Qr, "qr"),
        ] {
            let r = render(&preset(name, fmt).unwrap(), &vars, None).expect("render");
            let path = format!("{dir}/{name}-{tag}.jpg");
            std::fs::write(&path, &r.jpg).unwrap();
            println!(
                "{path} {}×{} {}KB q{}",
                r.width,
                r.height,
                r.jpg.len() / 1024,
                r.quality
            );
        }
    }
}
