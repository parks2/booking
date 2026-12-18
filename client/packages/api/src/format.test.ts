import { describe, expect, it } from "vitest";
import { imageUri, kindLabel, setAssetBase, won } from "./format";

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
