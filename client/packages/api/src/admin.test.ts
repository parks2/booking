import { describe, expect, it } from "vitest";
import { addTextElement, draftLayout, isRequiredElement, kb, patchElement, removeElement, type MmsDraft } from "./admin";

const draft = (): MmsDraft => ({
  preset: "image_top",
  barcodeFormat: "code128",
  canvasW: 640,
  canvasH: 960,
  layout: {
    elements: [
      { type: "product_image", x: 0, y: 0, w: 640, h: 400 },
      { type: "barcode", x: 40, y: 526, w: 560, h: 190 },
      { type: "coupon_code", x: 40, y: 724, w: 560, h: 56, size: 40 },
    ],
  } as unknown as MmsDraft["layout"],
});

describe("생성기 도우미", () => {
  it("요소 고치기는 정수·0 이상으로", () => {
    const d = patchElement(draft(), 1, { w: 300.6, y: -5 });
    expect(draftLayout(d).elements[1]).toMatchObject({ w: 301, y: 0, x: 40 });
    expect(draftLayout(draft()).elements[1]!.w).toBe(560);
  });
  it("바코드·쿠폰번호는 뺄 수 없다", () => {
    expect(isRequiredElement("barcode")).toBe(true);
    expect(draftLayout(removeElement(draft(), 1)).elements).toHaveLength(3);
    expect(draftLayout(removeElement(draft(), 0)).elements.map((e) => e.type)).toEqual(["barcode", "coupon_code"]);
  });
  it("문구 더하기", () => {
    const e = draftLayout(addTextElement(draft(), "안내")).elements.at(-1)!;
    expect(e).toMatchObject({ type: "text", value: "안내", y: 840, w: 560 });
  });
  it("kb", () => expect(kb(56320)).toBe("55.0KB"));
});
