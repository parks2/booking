//! 바코드 이미지 스캔 확인 (개발용, BR-25g "스캔 확인"을 손으로 할 때):
//! `cargo run -p mms_render --example scan -- <jpg|png>...` → 파일마다 읽은 형식과 값
fn main() {
    let mut failed = false;
    for path in std::env::args().skip(1) {
        let img = match image::open(&path) {
            Ok(i) => i.to_luma8(),
            Err(e) => {
                eprintln!("{path}: 열 수 없음 ({e})");
                failed = true;
                continue;
            }
        };
        let (w, h) = img.dimensions();
        match rxing::helpers::detect_in_luma(img.into_raw(), w, h, None) {
            Ok(r) => println!("{path}: {:?} {}", r.getBarcodeFormat(), r.getText()),
            Err(e) => {
                eprintln!("{path}: 읽지 못함 ({e})");
                failed = true;
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}
