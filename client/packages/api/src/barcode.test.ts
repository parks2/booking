import { describe, expect, it } from "vitest";
import { barRuns, code128Modules, code128Symbols, qrModules } from "./barcode";

describe("CODE128", () => {
  it("짝수 자리 숫자는 C 세트 + 검사 기호", () => {
    // 105 + 12·1 + 34·2 + 56·3 + 78·4 + 90·5 + 12·6 = 1187 → 1187 % 103 = 54
    expect(code128Symbols("123456789012")).toEqual([105, 12, 34, 56, 78, 90, 12, 54, 106]);
  });
  it("그 밖은 B 세트", () => {
    // 104 + 33·1 + 34·2 + 35·3 = 310 → 1
    expect(code128Symbols("ABC")).toEqual([104, 33, 34, 35, 1, 106]);
    expect(code128Symbols("12345")?.[0]).toBe(104);
    expect(code128Symbols("한글")).toBeNull();
    expect(code128Symbols("")).toBeNull();
  });
  it("모듈 수 = 여백 + 기호×11 + 정지 13", () => {
    const m = code128Modules("123456789012")!;
    expect(m.length).toBe(10 + 8 * 11 + 13 + 10);
    expect(m.slice(0, 10).every((x) => !x)).toBe(true);
    expect(m[10]).toBe(true);
    // 정지 기호는 막대 2개로 끝난다
    expect(m.slice(-12)).toEqual([true, true, ...Array(10).fill(false)]);
  });
  it("막대 묶음", () => {
    expect(barRuns([false, true, true, false, true])).toEqual([
      [1, 2],
      [4, 1],
    ]);
  });
});

describe("QR", () => {
  it("숫자 12자리는 21×21 (버전 1)", () => {
    const q = qrModules("123456789012")!;
    expect(q.length).toBe(21);
    // 찾기 패턴 왼쪽 위 모서리
    expect(q[0]!.slice(0, 7).every(Boolean)).toBe(true);
  });
});
