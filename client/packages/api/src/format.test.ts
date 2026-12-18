import { describe, expect, it } from "vitest";
import { imageUri, kindLabel, richLines, setAssetBase, won } from "./format";

describe("format", () => {
  it("won", () => {
    expect(won(45000)).toBe("45,000원");
    expect(won(0)).toBe("0원");
    expect(won(1234567)).toBe("1,234,567원");
  });
  it("imageUri", () => {
    expect(imageUri("sample://surf")).toBeNull();
    expect(imageUri(null)).toBeNull();
    expect(imageUri("https://cdn.example/a.jpg")).toBe("https://cdn.example/a.jpg");
    // 로컬 저장소 상대 주소: 웹은 같은 출처, 앱은 API 주소를 붙인다
    expect(imageUri("/files/products/a.jpg")).toBe("/files/products/a.jpg");
    setAssetBase("http://10.0.2.2:8080/");
    expect(imageUri("/files/products/a.jpg")).toBe("http://10.0.2.2:8080/files/products/a.jpg");
    expect(imageUri("//evil.example/a.jpg")).toBeNull();
    setAssetBase("");
  });
  it("kindLabel", () => {
    expect(kindLabel("voucher")).toBe("이용권");
    expect(kindLabel("exchange")).toBe("교환권");
  });
});

describe("richLines", () => {
  it("굵게·목록만 나눈다", () => {
    expect(richLines("**준비물**\n- 수영복 **필수**\n\n그 외")).toEqual([
      { list: false, parts: [{ text: "준비물", bold: true }] },
      { list: true, parts: [{ text: "수영복 ", bold: false }, { text: "필수", bold: true }] },
      { list: false, parts: [{ text: "그 외", bold: false }] },
    ]);
  });
});
