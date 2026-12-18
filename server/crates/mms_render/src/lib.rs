//! MMS 쿠폰 이미지 합성 (F-812, BR-25e·25g).
//!
//! 바코드는 벤더 쿠폰번호로 **직접 생성**하고, 생성기 템플릿(게시 버전)의 레이아웃대로 상품 이미지·문구와
//! 메모리에서 합성해 JPG로 돌려준다. 결과는 저장하지 않는다(바코드가 곧 쿠폰번호).
//! 어드민 미리보기와 worker 발송이 이 함수 하나를 같이 써서 미리보기와 실제 발송이 같다.
//!
//! 레이아웃 JSON (`mms_image_template_versions.layout`):
//! ```json
//! {"background": "#FFFFFF",
//!  "elements": [
//!    {"type": "product_image", "x": 0, "y": 0, "w": 640, "h": 400},
//!    {"type": "text", "x": 40, "y": 420, "w": 560, "h": 44, "value": "{display_name}", "size": 34, "minSize": 24, "bold": true},
//!    {"type": "barcode", "x": 40, "y": 560, "w": 560, "h": 170},
//!    {"type": "coupon_code", "x": 40, "y": 740, "w": 560, "h": 52, "size": 40, "bold": true, "align": "center"}]}
//! ```
//! 문구 변수: `{brand}` `{display_name}` `{valid_until}` `{usage_place}` `{service_name}`
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use image::{imageops, Rgb, RgbImage};
use serde::{Deserialize, Serialize};

mod presets;
pub use presets::{preset, preset_json, PRESETS};

static REGULAR: &[u8] = include_bytes!("../fonts/NotoSansKR-Regular.subset.ttf");
static BOLD: &[u8] = include_bytes!("../fonts/NotoSansKR-Bold.subset.ttf");

/// 발송사 MMS 이미지 용량 상한 (솔라피 200KB, O-13). 넘으면 품질을 낮춰 다시 압축한다
pub const MAX_JPG_BYTES: usize = 200 * 1024;
/// Code128 한 모듈(가장 가는 막대)의 최소 픽셀. 휴대폰 화면을 매장 스캐너로 읽을 수 있는 하한
pub const MIN_MODULE_PX: u32 = 2;
/// QR 한 칸의 최소 픽셀
pub const MIN_QR_MODULE_PX: u32 = 4;
/// 1D 바코드 최소 높이
pub const MIN_BARCODE_H: u32 = 80;
/// 좌우 여백(quiet zone): Code128은 10모듈, QR은 4모듈
const QUIET_1D: u32 = 10;
const QUIET_QR: u32 = 4;
/// 크기·겹침 검사에 쓰는 샘플 쿠폰번호 (기프티쇼 등 12자리)
pub const SAMPLE_CODE: &str = "123456789012";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarcodeFormat {
    Code128,
    Qr,
}

impl BarcodeFormat {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "code128" => Some(Self::Code128),
            "qr" => Some(Self::Qr),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Element {
    /// 업체 상품 이미지 (객체 저장소). 없으면 브랜드명을 넣은 빈 칸
    ProductImage {
        x: u32,
        y: u32,
        w: u32,
        h: u32,
    },
    /// 서비스 로고 자리. 1단계는 서비스 이름 글자
    Logo {
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        #[serde(default = "white")]
        color: String,
    },
    /// 색 띠 (브랜드 색 틀)
    Rect {
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        color: String,
    },
    Text {
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        /// 고정 문구 또는 `{변수}`가 섞인 문구
        value: String,
        #[serde(default = "default_size")]
        size: f32,
        #[serde(default, rename = "minSize")]
        min_size: Option<f32>,
        #[serde(default)]
        bold: bool,
        #[serde(default = "ink")]
        color: String,
        #[serde(default)]
        align: Align,
    },
    Barcode {
        x: u32,
        y: u32,
        w: u32,
        h: u32,
    },
    /// 쿠폰번호 숫자 (4자리씩 띄어 쓰기)
    CouponCode {
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        #[serde(default = "code_size")]
        size: f32,
        #[serde(default = "yes")]
        bold: bool,
        #[serde(default = "ink")]
        color: String,
        #[serde(default = "center")]
        align: Align,
    },
}

fn default_size() -> f32 {
    28.0
}
fn code_size() -> f32 {
    40.0
}
fn yes() -> bool {
    true
}
fn ink() -> String {
    "#1C1B19".into()
}
fn white() -> String {
    "#FFFFFF".into()
}
fn center() -> Align {
    Align::Center
}

impl Element {
    pub fn kind(&self) -> &'static str {
        match self {
            Element::ProductImage { .. } => "product_image",
            Element::Logo { .. } => "logo",
            Element::Rect { .. } => "rect",
            Element::Text { .. } => "text",
            Element::Barcode { .. } => "barcode",
            Element::CouponCode { .. } => "coupon_code",
        }
    }
    pub fn rect(&self) -> (u32, u32, u32, u32) {
        match *self {
            Element::ProductImage { x, y, w, h }
            | Element::Logo { x, y, w, h, .. }
            | Element::Rect { x, y, w, h, .. }
            | Element::Text { x, y, w, h, .. }
            | Element::Barcode { x, y, w, h }
            | Element::CouponCode { x, y, w, h, .. } => (x, y, w, h),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default = "white")]
    pub background: String,
    pub elements: Vec<Element>,
}

/// 게시 버전 한 개 (`mms_image_template_versions` 행)
#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    pub canvas_w: u32,
    pub canvas_h: u32,
    pub barcode_format: BarcodeFormat,
    pub layout: Layout,
}

/// 이미지에 들어갈 값. 쿠폰의 **주문 당시** 상품명·유효기간 (BR-25g)
#[derive(Debug, Clone, Default)]
pub struct Vars {
    pub brand: String,
    /// 제휴 상품명 (`products.mms_display_name`, 없으면 브랜드 + 상품명)
    pub display_name: String,
    pub coupon_code: String,
    /// "2027.03.17"
    pub valid_until: String,
    pub usage_place: String,
    pub service_name: String,
}

impl Vars {
    fn fill(&self, s: &str) -> String {
        s.replace("{brand}", &self.brand)
            .replace("{display_name}", &self.display_name)
            .replace("{valid_until}", &self.valid_until)
            .replace("{usage_place}", &self.usage_place)
            .replace("{service_name}", &self.service_name)
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum RenderError {
    #[error("바코드·쿠폰번호 칸이 없어요")]
    MissingElement(&'static str),
    #[error("{0} 칸이 이미지 밖으로 나가요")]
    OutOfCanvas(&'static str),
    #[error("바코드가 너무 작아요 (막대 {module_px}px, 최소 {min_px}px). 바코드 칸을 넓혀 주세요")]
    BarcodeTooSmall { module_px: u32, min_px: u32 },
    #[error("바코드가 {0} 칸과 겹쳐요")]
    ElementOverlap(&'static str),
    #[error("바코드로 만들 수 없는 쿠폰번호예요")]
    InvalidCode,
    #[error("이미지가 {0}바이트로 너무 커요")]
    TooLarge(usize),
    #[error("상품 이미지를 읽을 수 없어요: {0}")]
    Image(String),
    #[error("레이아웃 형식 오류: {0}")]
    Layout(String),
}

impl RenderError {
    /// API 오류 코드 (05-api §4 `422 BARCODE_TOO_SMALL`·`ELEMENT_OVERLAP`)
    pub fn code(&self) -> &'static str {
        match self {
            RenderError::MissingElement(_) => "MISSING_ELEMENT",
            RenderError::OutOfCanvas(_) => "OUT_OF_CANVAS",
            RenderError::BarcodeTooSmall { .. } => "BARCODE_TOO_SMALL",
            RenderError::ElementOverlap(_) => "ELEMENT_OVERLAP",
            RenderError::InvalidCode => "INVALID_CODE",
            RenderError::TooLarge(_) => "TOO_LARGE",
            RenderError::Image(_) => "IMAGE",
            RenderError::Layout(_) => "LAYOUT",
        }
    }
}

impl Layout {
    pub fn from_json(v: &serde_json::Value) -> Result<Self, RenderError> {
        serde_json::from_value(v.clone()).map_err(|e| RenderError::Layout(e.to_string()))
    }
}

/// 렌더 결과. 저장하지 않고 바로 발송사에 올린다
#[derive(Debug, Clone)]
pub struct Rendered {
    pub jpg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub quality: u8,
}

/// 저장·게시 전 검사 (BR-25g): 필수 칸, 캔버스 안, 바코드 크기·여백(샘플 쿠폰번호 기준), 겹침
pub fn check(t: &Template) -> Result<(), RenderError> {
    check_with(t, SAMPLE_CODE)
}

fn check_with(t: &Template, code: &str) -> Result<(), RenderError> {
    let els = &t.layout.elements;
    for need in ["barcode", "coupon_code"] {
        if !els.iter().any(|e| e.kind() == need) {
            return Err(RenderError::MissingElement(need));
        }
    }
    for e in els {
        let (x, y, w, h) = e.rect();
        if w == 0 || h == 0 || x + w > t.canvas_w || y + h > t.canvas_h {
            return Err(RenderError::OutOfCanvas(e.kind()));
        }
    }
    for b in els.iter().filter(|e| e.kind() == "barcode") {
        let (_, _, w, h) = b.rect();
        barcode_geometry(t.barcode_format, code, w, h)?;
        // 바코드는 다른 칸과 겹칠 수 없다. 배경 색 띠(rect)는 예외
        for o in els
            .iter()
            .filter(|o| !std::ptr::eq(*o, b) && o.kind() != "rect")
        {
            if overlaps(b.rect(), o.rect()) {
                return Err(RenderError::ElementOverlap(o.kind()));
            }
        }
    }
    Ok(())
}

fn overlaps(a: (u32, u32, u32, u32), b: (u32, u32, u32, u32)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

/// 바코드 모듈(0/1)과 한 모듈 픽셀
struct Geometry {
    /// 1D: 한 줄, QR: n×n
    modules: Vec<bool>,
    side: u32,
    module_px: u32,
    quiet: u32,
}

fn encode_code128(code: &str) -> Result<Vec<bool>, RenderError> {
    if code.is_empty() || !code.is_ascii() {
        return Err(RenderError::InvalidCode);
    }
    // 숫자만이고 짝수 자리면 C 세트(두 자리씩, 막대가 가장 짧다), 아니면 B 세트
    let all_digits = code.bytes().all(|b| b.is_ascii_digit());
    let data = if all_digits && code.len().is_multiple_of(2) {
        format!("Ć{code}")
    } else {
        format!("Ɓ{code}")
    };
    let sym = barcoders::sym::code128::Code128::new(&data).map_err(|_| RenderError::InvalidCode)?;
    Ok(sym.encode().into_iter().map(|m| m == 1).collect())
}

fn barcode_geometry(
    fmt: BarcodeFormat,
    code: &str,
    w: u32,
    h: u32,
) -> Result<Geometry, RenderError> {
    match fmt {
        BarcodeFormat::Code128 => {
            let modules = encode_code128(code)?;
            let n = modules.len() as u32;
            let module_px = w / (n + 2 * QUIET_1D);
            if module_px < MIN_MODULE_PX {
                return Err(RenderError::BarcodeTooSmall {
                    module_px,
                    min_px: MIN_MODULE_PX,
                });
            }
            if h < MIN_BARCODE_H {
                return Err(RenderError::BarcodeTooSmall {
                    module_px,
                    min_px: MIN_MODULE_PX,
                });
            }
            Ok(Geometry {
                modules,
                side: n,
                module_px,
                quiet: QUIET_1D,
            })
        }
        BarcodeFormat::Qr => {
            let qr =
                qrcode::QrCode::with_error_correction_level(code.as_bytes(), qrcode::EcLevel::M)
                    .map_err(|_| RenderError::InvalidCode)?;
            let n = qr.width() as u32;
            let module_px = w.min(h) / (n + 2 * QUIET_QR);
            if module_px < MIN_QR_MODULE_PX {
                return Err(RenderError::BarcodeTooSmall {
                    module_px,
                    min_px: MIN_QR_MODULE_PX,
                });
            }
            let modules = qr
                .to_colors()
                .into_iter()
                .map(|c| c == qrcode::Color::Dark)
                .collect();
            Ok(Geometry {
                modules,
                side: n,
                module_px,
                quiet: QUIET_QR,
            })
        }
    }
}

/// "123456789012" → "1234 5678 9012" (목업: 4자리씩 띄어 쓰기)
pub fn group_code(code: &str) -> String {
    code.chars()
        .collect::<Vec<_>>()
        .chunks(4)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_color(s: &str) -> Rgb<u8> {
    let h = s.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
    if h.len() == 6 {
        Rgb([p(0), p(2), p(4)])
    } else {
        Rgb([0, 0, 0])
    }
}

fn font(bold: bool) -> FontRef<'static> {
    FontRef::try_from_slice(if bold { BOLD } else { REGULAR }).expect("내장 글꼴")
}

/// 글자 크기는 CSS처럼 em 기준 px. ab_glyph의 PxScale은 줄 높이 기준이라 바꿔 준다
fn px(f: &FontRef<'_>, size: f32) -> PxScale {
    f.pt_to_px_scale(size).unwrap_or(PxScale::from(size))
}

fn text_width(f: &FontRef<'_>, size: f32, s: &str) -> f32 {
    let sf = f.as_scaled(px(f, size));
    let mut w = 0.0;
    let mut prev = None;
    for ch in s.chars() {
        let id = sf.glyph_id(ch);
        if let Some(p) = prev {
            w += sf.kern(p, id);
        }
        w += sf.h_advance(id);
        prev = Some(id);
    }
    w
}

/// 넘치면 최소 크기까지 줄이고, 그래도 넘치면 말줄임 (BR-25g). (글자 크기, 문구)
pub fn fit_text(bold: bool, size: f32, min_size: f32, max_w: f32, s: &str) -> (f32, String) {
    let f = font(bold);
    let mut sz = size;
    while sz > min_size && text_width(&f, sz, s) > max_w {
        sz -= 1.0;
    }
    if text_width(&f, sz, s) <= max_w {
        return (sz, s.to_string());
    }
    let mut chars: Vec<char> = s.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let t: String = chars.iter().collect::<String>().trim_end().to_string() + "…";
        if text_width(&f, sz, &t) <= max_w {
            return (sz, t);
        }
    }
    (sz, String::new())
}

fn draw_text(
    img: &mut RgbImage,
    rect: (u32, u32, u32, u32),
    s: &str,
    (size, min): (f32, f32),
    bold: bool,
    color: Rgb<u8>,
    align: Align,
) {
    let (x, y, w, h) = rect;
    let (sz, s) = fit_text(bold, size, min, w as f32, s);
    let f = font(bold);
    let scale = px(&f, sz);
    let sf = f.as_scaled(scale);
    let tw = text_width(&f, sz, &s);
    let mut pen_x = x as f32
        + match align {
            Align::Left => 0.0,
            Align::Center => (w as f32 - tw) / 2.0,
            Align::Right => w as f32 - tw,
        };
    // 칸 안에서 세로 가운데
    let line_h = sf.ascent() - sf.descent();
    let baseline = y as f32 + (h as f32 - line_h) / 2.0 + sf.ascent();
    let mut prev = None;
    for ch in s.chars() {
        let id = sf.glyph_id(ch);
        if let Some(p) = prev {
            pen_x += sf.kern(p, id);
        }
        let g = id.with_scale_and_position(scale, ab_glyph::point(pen_x, baseline));
        pen_x += sf.h_advance(id);
        prev = Some(id);
        if let Some(o) = f.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|gx, gy, cov| {
                let px = b.min.x as i32 + gx as i32;
                let py = b.min.y as i32 + gy as i32;
                // 칸 밖으로는 그리지 않는다 (겹침 검사와 같은 경계)
                if px < x as i32 || py < y as i32 || px >= (x + w) as i32 || py >= (y + h) as i32 {
                    return;
                }
                if px as u32 >= img.width() || py as u32 >= img.height() {
                    return;
                }
                let dst = img.get_pixel_mut(px as u32, py as u32);
                let a = cov.clamp(0.0, 1.0);
                for i in 0..3 {
                    dst.0[i] = (dst.0[i] as f32 * (1.0 - a) + color.0[i] as f32 * a).round() as u8;
                }
            });
        }
    }
}

fn fill(img: &mut RgbImage, (x, y, w, h): (u32, u32, u32, u32), c: Rgb<u8>) {
    for py in y..(y + h).min(img.height()) {
        for px in x..(x + w).min(img.width()) {
            img.put_pixel(px, py, c);
        }
    }
}

fn draw_barcode(img: &mut RgbImage, rect: (u32, u32, u32, u32), g: &Geometry, fmt: BarcodeFormat) {
    let (x, y, w, h) = rect;
    // 여백 포함 흰 바탕 (상품 이미지 위에 놓여도 읽히게)
    fill(img, rect, Rgb([255, 255, 255]));
    let black = Rgb([0, 0, 0]);
    match fmt {
        BarcodeFormat::Code128 => {
            let total = (g.side + 2 * g.quiet) * g.module_px;
            let x0 = x + (w - total) / 2 + g.quiet * g.module_px;
            for (i, on) in g.modules.iter().enumerate() {
                if *on {
                    fill(img, (x0 + i as u32 * g.module_px, y, g.module_px, h), black);
                }
            }
        }
        BarcodeFormat::Qr => {
            let total = (g.side + 2 * g.quiet) * g.module_px;
            let x0 = x + (w - total) / 2 + g.quiet * g.module_px;
            let y0 = y + (h - total) / 2 + g.quiet * g.module_px;
            for (i, on) in g.modules.iter().enumerate() {
                if *on {
                    let (cx, cy) = (i as u32 % g.side, i as u32 / g.side);
                    fill(
                        img,
                        (
                            x0 + cx * g.module_px,
                            y0 + cy * g.module_px,
                            g.module_px,
                            g.module_px,
                        ),
                        black,
                    );
                }
            }
        }
    }
}

fn draw_product_image(
    img: &mut RgbImage,
    rect: (u32, u32, u32, u32),
    bytes: Option<&[u8]>,
    brand: &str,
) -> Result<(), RenderError> {
    let (x, y, w, h) = rect;
    let Some(bytes) = bytes else {
        // 업체 이미지가 없으면 빈 칸에 브랜드명 (발송은 막지 않는다)
        fill(img, rect, parse_color("#E7E1D8"));
        draw_text(
            img,
            rect,
            brand,
            (40.0, 24.0),
            true,
            parse_color("#5C5852"),
            Align::Center,
        );
        return Ok(());
    };
    let src = image::load_from_memory(bytes)
        .map_err(|e| RenderError::Image(e.to_string()))?
        .to_rgb8();
    // cover: 칸을 가득 채우고 넘치는 쪽을 가운데 기준으로 자른다
    let scale = (w as f32 / src.width() as f32).max(h as f32 / src.height() as f32);
    let (rw, rh) = (
        (src.width() as f32 * scale).ceil() as u32,
        (src.height() as f32 * scale).ceil() as u32,
    );
    let resized = imageops::resize(&src, rw.max(w), rh.max(h), imageops::FilterType::Triangle);
    let cropped = imageops::crop_imm(
        &resized,
        (resized.width() - w) / 2,
        (resized.height() - h) / 2,
        w,
        h,
    )
    .to_image();
    imageops::replace(img, &cropped, x as i64, y as i64);
    Ok(())
}

/// 합성 → JPG. 바코드 크기·겹침은 실제 쿠폰번호로 다시 검사한다
pub fn render(
    t: &Template,
    v: &Vars,
    product_image: Option<&[u8]>,
) -> Result<Rendered, RenderError> {
    check_with(t, &v.coupon_code)?;
    let mut img = RgbImage::from_pixel(t.canvas_w, t.canvas_h, parse_color(&t.layout.background));
    // 그리는 순서: 배경(색 띠·상품 이미지) → 글자 → 바코드 (바코드가 맨 위)
    let order = |e: &Element| match e {
        Element::Rect { .. } => 0,
        Element::ProductImage { .. } => 1,
        Element::Barcode { .. } => 3,
        _ => 2,
    };
    let mut els: Vec<&Element> = t.layout.elements.iter().collect();
    els.sort_by_key(|e| order(e));
    for e in els {
        match e {
            Element::Rect { color, .. } => fill(&mut img, e.rect(), parse_color(color)),
            Element::ProductImage { .. } => {
                draw_product_image(&mut img, e.rect(), product_image, &v.brand)?
            }
            Element::Logo { color, .. } => {
                let (_, _, _, h) = e.rect();
                draw_text(
                    &mut img,
                    e.rect(),
                    &v.service_name,
                    (h as f32 * 0.7, 14.0),
                    true,
                    parse_color(color),
                    Align::Left,
                )
            }
            Element::Text {
                value,
                size,
                min_size,
                bold,
                color,
                align,
                ..
            } => {
                let s = v.fill(value);
                draw_text(
                    &mut img,
                    e.rect(),
                    &s,
                    (*size, min_size.unwrap_or(*size)),
                    *bold,
                    parse_color(color),
                    *align,
                )
            }
            Element::CouponCode {
                size,
                bold,
                color,
                align,
                ..
            } => {
                // 쿠폰번호는 말줄임하면 안 된다 → 최소 크기를 낮게 잡아 칸에 맞춘다
                draw_text(
                    &mut img,
                    e.rect(),
                    &group_code(&v.coupon_code),
                    (*size, 12.0),
                    *bold,
                    parse_color(color),
                    *align,
                )
            }
            Element::Barcode { w, h, .. } => {
                let g = barcode_geometry(t.barcode_format, &v.coupon_code, *w, *h)?;
                draw_barcode(&mut img, e.rect(), &g, t.barcode_format);
            }
        }
    }
    encode_jpg(img)
}

fn encode_jpg(img: RgbImage) -> Result<Rendered, RenderError> {
    let (width, height) = img.dimensions();
    let mut last = 0;
    for quality in [90u8, 82, 74, 66, 58, 50] {
        let mut buf = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality)
            .encode_image(&img)
            .map_err(|e| RenderError::Image(e.to_string()))?;
        if buf.len() <= MAX_JPG_BYTES {
            return Ok(Rendered {
                jpg: buf,
                width,
                height,
                quality,
            });
        }
        last = buf.len();
    }
    Err(RenderError::TooLarge(last))
}

#[cfg(test)]
mod tests;
