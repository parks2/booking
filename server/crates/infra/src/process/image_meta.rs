//! 올린 사진의 메타데이터 지우기: 촬영 위치(GPS)·기기·시각 같은 EXIF·XMP·IPTC·글 조각.
//! 화질을 지키려고 다시 인코딩하지 않고 메타데이터 덩어리만 뺀다. 색 정보(ICC, Adobe)는 남긴다.
//! 단, JPEG이 EXIF 회전값으로 세워 보이게 돼 있으면(휴대폰 세로 사진) 회전을 적용해 다시 저장한다 —
//! EXIF를 빼면 옆으로 누워 보이기 때문

/// JPEG: APP1(EXIF·XMP)·APP13(IPTC)·COM 세그먼트 빼기. 스캔 시작(SOS) 뒤는 그대로
fn strip_jpeg(b: &[u8]) -> Option<Vec<u8>> {
    if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 {
        return None;
    }
    let mut out = Vec::with_capacity(b.len());
    out.extend_from_slice(&b[..2]);
    let mut i = 2;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            return None;
        }
        let marker = b[i + 1];
        if marker == 0xFF {
            // 채움 바이트
            i += 1;
            continue;
        }
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            out.extend_from_slice(&b[i..i + 2]);
            i += 2;
            continue;
        }
        if marker == 0xD9 {
            out.extend_from_slice(&b[i..]);
            return Some(out);
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        let end = i + 2 + len;
        if len < 2 || end > b.len() {
            return None;
        }
        if marker == 0xDA {
            out.extend_from_slice(&b[i..]);
            return Some(out);
        }
        let drop = matches!(marker, 0xE1 | 0xED | 0xFE);
        if !drop {
            out.extend_from_slice(&b[i..end]);
        }
        i = end;
    }
    None
}

/// PNG: eXIf·tEXt·zTXt·iTXt·tIME 청크 빼기
fn strip_png(b: &[u8]) -> Option<Vec<u8>> {
    const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if !b.starts_with(SIG) {
        return None;
    }
    let mut out = Vec::with_capacity(b.len());
    out.extend_from_slice(SIG);
    let mut i = SIG.len();
    while i + 12 <= b.len() {
        let len = u32::from_be_bytes(b[i..i + 4].try_into().ok()?) as usize;
        let end = i.checked_add(12 + len)?;
        if end > b.len() {
            return None;
        }
        let kind = &b[i + 4..i + 8];
        if !matches!(kind, b"eXIf" | b"tEXt" | b"zTXt" | b"iTXt" | b"tIME") {
            out.extend_from_slice(&b[i..end]);
        }
        i = end;
        if kind == b"IEND" {
            return Some(out);
        }
    }
    None
}

/// WebP: EXIF·XMP 청크 빼고 VP8X 플래그·RIFF 크기 맞추기
fn strip_webp(b: &[u8]) -> Option<Vec<u8>> {
    if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        return None;
    }
    let mut body = Vec::with_capacity(b.len());
    body.extend_from_slice(b"WEBP");
    let mut i = 12;
    while i + 8 <= b.len() {
        let kind = &b[i..i + 4];
        let len = u32::from_le_bytes(b[i + 4..i + 8].try_into().ok()?) as usize;
        let padded = len + (len & 1);
        let end = (i + 8).checked_add(padded)?.min(b.len());
        if i + 8 + len > b.len() {
            return None;
        }
        match kind {
            b"EXIF" | b"XMP " => {}
            b"VP8X" => {
                let start = body.len();
                body.extend_from_slice(&b[i..end]);
                // 플래그: 0x08 EXIF, 0x04 XMP
                body[start + 8] &= !(0x08 | 0x04);
            }
            _ => body.extend_from_slice(&b[i..end]),
        }
        i = end;
    }
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    Some(out)
}

/// JPEG EXIF 회전값이 기본이 아니면 회전을 적용해 다시 인코딩 (품질 90, 메타데이터 없이)
fn reorient_jpeg(b: &[u8]) -> Option<Vec<u8>> {
    use image::ImageDecoder;
    let mut dec = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(b)).ok()?;
    let orientation = dec.orientation().ok()?;
    if orientation == image::metadata::Orientation::NoTransforms {
        return None;
    }
    let mut img = image::DynamicImage::from_decoder(dec).ok()?;
    img.apply_orientation(orientation);
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img.to_rgb8())
        .ok()?;
    Some(out)
}

/// 확장자(`inspect` 결과)에 맞춰 메타데이터를 뺀 바이트. 구조를 못 읽으면 원본 그대로 (형식 검사는 이미 통과)
pub fn strip_metadata(ext: &str, bytes: Vec<u8>) -> Vec<u8> {
    let stripped = match ext {
        "jpg" => reorient_jpeg(&bytes).or_else(|| strip_jpeg(&bytes)),
        "png" => strip_png(&bytes),
        "webp" => strip_webp(&bytes),
        _ => None,
    };
    stripped.unwrap_or(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg_with_exif(orientation: u16) -> Vec<u8> {
        let img = image::DynamicImage::new_rgb8(4, 2);
        let mut plain = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut plain),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
        // 최소 EXIF (리틀 엔디언 TIFF, IFD0에 Orientation 하나 + GPS 흉내 문자열)
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&(orientation as u32).to_le_bytes());
        tiff.extend_from_slice(&0u32.to_le_bytes());
        tiff.extend_from_slice(b"GPS 37.5665N 126.9780E");
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);
        let mut out = plain[..2].to_vec();
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&app1);
        out.extend_from_slice(&[0xFF, 0xFE, 0x00, 0x07]);
        out.extend_from_slice(b"hello");
        out.extend_from_slice(&plain[2..]);
        out
    }

    fn contains(h: &[u8], n: &[u8]) -> bool {
        h.windows(n.len()).any(|w| w == n)
    }

    #[test]
    fn jpeg_exif_and_comment_removed_image_kept() {
        let src = jpeg_with_exif(1);
        assert!(contains(&src, b"GPS 37.5665N"));
        let out = strip_metadata("jpg", src.clone());
        assert!(
            !contains(&out, b"GPS 37.5665N")
                && !contains(&out, b"Exif\0\0")
                && !contains(&out, b"hello")
        );
        let a = image::load_from_memory(&src).unwrap();
        let b = image::load_from_memory(&out).unwrap();
        assert_eq!((b.width(), b.height()), (4, 2));
        assert_eq!(a.to_rgb8().as_raw(), b.to_rgb8().as_raw(), "화소는 그대로");
    }

    #[test]
    fn jpeg_rotation_applied_when_exif_says_rotated() {
        // 6 = 시계 방향 90도: 4x2 → 2x4로 세워 저장
        let out = strip_metadata("jpg", jpeg_with_exif(6));
        assert!(!contains(&out, b"GPS 37.5665N"));
        let img = image::load_from_memory(&out).unwrap();
        assert_eq!((img.width(), img.height()), (2, 4));
    }

    #[test]
    fn png_text_and_exif_chunks_removed() {
        let mut png = Vec::new();
        image::DynamicImage::new_rgb8(3, 3)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        // IHDR 뒤에 tEXt 청크 끼워 넣기 (CRC는 검사 대상이 아니라 0)
        let ihdr_end = 8 + 12 + 13;
        let mut chunk = (b"Location\0Seoul".len() as u32).to_be_bytes().to_vec();
        chunk.extend_from_slice(b"tEXtLocation\0Seoul");
        chunk.extend_from_slice(&[0, 0, 0, 0]);
        let mut src = png[..ihdr_end].to_vec();
        src.extend_from_slice(&chunk);
        src.extend_from_slice(&png[ihdr_end..]);
        let out = strip_metadata("png", src);
        assert_eq!(out, png);
    }

    #[test]
    fn webp_exif_removed_and_sizes_fixed() {
        // VP8X(EXIF 플래그) + 가짜 VP8L + EXIF
        let mut body = b"WEBP".to_vec();
        body.extend_from_slice(b"VP8X");
        body.extend_from_slice(&10u32.to_le_bytes());
        body.extend_from_slice(&[0x08, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
        body.extend_from_slice(b"VP8L");
        body.extend_from_slice(&3u32.to_le_bytes());
        body.extend_from_slice(&[1, 2, 3, 0]);
        body.extend_from_slice(b"EXIF");
        body.extend_from_slice(&5u32.to_le_bytes());
        body.extend_from_slice(b"GPS!!\0");
        let mut src = b"RIFF".to_vec();
        src.extend_from_slice(&(body.len() as u32).to_le_bytes());
        src.extend_from_slice(&body);
        let out = strip_metadata("webp", src);
        assert!(!contains(&out, b"EXIF") && !contains(&out, b"GPS!!"));
        assert_eq!(
            u32::from_le_bytes(out[4..8].try_into().unwrap()) as usize,
            out.len() - 8
        );
        assert_eq!(out[20] & 0x08, 0, "VP8X EXIF 플래그 꺼짐");
        assert!(contains(&out, b"VP8L"));
    }

    #[test]
    fn unknown_structure_returned_unchanged() {
        assert_eq!(strip_metadata("jpg", vec![1, 2, 3]), vec![1, 2, 3]);
    }
}
