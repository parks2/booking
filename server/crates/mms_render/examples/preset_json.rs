//! 프리셋 레이아웃 JSON 출력 (시드·관리자 화면 초기값용): `cargo run -p mms_render --example preset_json -- image_top`
fn main() {
    let name = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "image_top".into());
    match mms_render::preset_json(&name) {
        Some(v) => println!("{v}"),
        None => {
            eprintln!("프리셋 없음: {name} (있는 것: {:?})", mms_render::PRESETS);
            std::process::exit(2);
        }
    }
}
