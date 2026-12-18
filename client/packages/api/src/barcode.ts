/**
 * 쿠폰 페이지 바코드 (05-api §2.4 `barcode: {format, value}`). 서버가 형식을 정하고 화면이 그린다.
 * MMS 이미지(server `mms_render`)와 같은 규칙: 짝수 자리 숫자는 CODE128 C, 그 밖은 B. 좌우 여백 10모듈, QR 여백 4모듈.
 * 그림(SVG·View)은 앱마다 그리고, 여기서는 막대·칸 배열만 만든다.
 */
import qrcode from "qrcode-generator";

// CODE128 기호 0~106의 막대·여백 폭 (막대부터 번갈아). 103~105 시작 A·B·C, 106 정지
const PATTERNS = [
  "212222", "222122", "222221", "121223", "121322", "131222", "122213", "122312", "132212", "221213",
  "221312", "231212", "112232", "122132", "122231", "113222", "123122", "123221", "223211", "221132",
  "221231", "213212", "223112", "312131", "311222", "321122", "321221", "312212", "322112", "322211",
  "212123", "212321", "232121", "111323", "131123", "131321", "112313", "132113", "132311", "211313",
  "231113", "231311", "112133", "112331", "132131", "113123", "113321", "133121", "313121", "211331",
  "231131", "213113", "213311", "213131", "311123", "311321", "331121", "312113", "312311", "332111",
  "314111", "221411", "431111", "111224", "111422", "121124", "121421", "141122", "141221", "112214",
  "112412", "122114", "122411", "142112", "142211", "241211", "221114", "413111", "241112", "134111",
  "111242", "121142", "121241", "114212", "124112", "124211", "411212", "421112", "421211", "212141",
  "214121", "412121", "111143", "111341", "131141", "114113", "114311", "411113", "411311", "113141",
  "114131", "311141", "411131", "211412", "211214", "211232", "2331112",
];
const START_B = 104;
const START_C = 105;
const STOP = 106;

export const CODE128_QUIET = 10;
export const QR_QUIET = 4;

/** CODE128 기호 값 (시작 · 데이터 · 검사 · 정지). 못 만드는 글자면 null */
export function code128Symbols(value: string): number[] | null {
  if (!value) return null;
  const syms: number[] = [];
  if (value.length % 2 === 0 && /^\d+$/.test(value)) {
    syms.push(START_C);
    for (let i = 0; i < value.length; i += 2) syms.push(Number(value.slice(i, i + 2)));
  } else {
    syms.push(START_B);
    for (const ch of value) {
      const c = ch.charCodeAt(0);
      if (ch.length !== 1 || c < 32 || c > 126) return null;
      syms.push(c - 32);
    }
  }
  const check = syms.reduce((sum, s, i) => sum + s * Math.max(i, 1), 0) % 103;
  syms.push(check, STOP);
  return syms;
}

/** 모듈 단위 막대 (true = 검정). 좌우 여백 포함 */
export function code128Modules(value: string, quiet = CODE128_QUIET): boolean[] | null {
  const syms = code128Symbols(value);
  if (!syms) return null;
  const out: boolean[] = Array(quiet).fill(false);
  for (const s of syms) {
    [...(PATTERNS[s] ?? "")].forEach((w, i) => {
      for (let k = 0; k < Number(w); k++) out.push(i % 2 === 0);
    });
  }
  for (let k = 0; k < quiet; k++) out.push(false);
  return out;
}

/** QR 칸 (행 × 열, true = 검정). 오류 정정 M, 여백 제외 */
export function qrModules(value: string): boolean[][] | null {
  if (!value) return null;
  try {
    const qr = qrcode(0, "M");
    qr.addData(value, /^\d+$/.test(value) ? "Numeric" : "Byte");
    qr.make();
    const n = qr.getModuleCount();
    return Array.from({ length: n }, (_, r) => Array.from({ length: n }, (_, c) => qr.isDark(r, c)));
  } catch {
    return null;
  }
}

/** 이어진 막대를 [시작, 폭] 사각형으로 (SVG·View 그리기용) */
export function barRuns(modules: boolean[]): [number, number][] {
  const runs: [number, number][] = [];
  let start = -1;
  modules.forEach((dark, i) => {
    if (dark && start < 0) start = i;
    if (!dark && start >= 0) {
      runs.push([start, i - start]);
      start = -1;
    }
  });
  if (start >= 0) runs.push([start, modules.length - start]);
  return runs;
}
