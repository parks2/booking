/** 45000 → "45,000원" */
export function won(amount: number): string {
  return `${Math.trunc(amount).toLocaleString("ko-KR")}원`;
}

/** 개발용 `sample://` 이미지나 빈 값은 회색 슬롯으로 그린다 */
export function imageUri(url: string | null | undefined): string | null {
  return url && /^https?:\/\//.test(url) ? url : null;
}

/** 상품 종류 라벨 */
export function kindLabel(kind: string): string {
  return kind === "voucher" ? "이용권" : "교환권";
}
