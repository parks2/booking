import { describe, expect, it } from "vitest";
import { imageUri, kindLabel, won } from "./format";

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
  });
  it("kindLabel", () => {
    expect(kindLabel("voucher")).toBe("이용권");
    expect(kindLabel("exchange")).toBe("교환권");
  });
});
