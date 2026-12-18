/** 45000 → "45,000원" */
export function won(amount: number): string {
  return `${Math.trunc(amount).toLocaleString("ko-KR")}원`;
}

let assetBase = "";

/** 상대 주소 이미지(`/files/…`, 로컬 저장소) 앞에 붙일 서버 주소. 웹은 같은 출처라 비워 두고, 앱은 API 주소 */
export function setAssetBase(base: string) {
  assetBase = base.replace(/\/+$/, "");
}

/** 이미지 주소. 개발용 `sample://`이나 빈 값은 null → 회색 슬롯으로 그린다 */
export function imageUri(url: string | null | undefined): string | null {
  if (!url) return null;
  if (/^https?:\/\//.test(url)) return url;
  if (url.startsWith("/") && !url.startsWith("//")) return assetBase + url;
  return null;
}

/** 상품 종류 라벨 */
export function kindLabel(kind: string): string {
  return kind === "voucher" ? "이용권" : "교환권";
}
