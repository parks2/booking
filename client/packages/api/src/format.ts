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

/** 글 블록의 굵게(`**…**`)·목록(`- `)을 화면 조각으로 나눈다 (웹·앱 공통, HTML을 쓰지 않는다) */
export type RichLine = { list: boolean; parts: { text: string; bold: boolean }[] };
export function richLines(text: string): RichLine[] {
  return text
    .split("\n")
    .filter((l) => l.trim() !== "")
    .map((raw) => {
      const list = /^\s*[-•]\s+/.test(raw);
      const line = list ? raw.replace(/^\s*[-•]\s+/, "") : raw;
      const parts = line.split(/(\*\*[^*]+\*\*)/).filter(Boolean).map((t) =>
        t.startsWith("**") && t.endsWith("**") && t.length > 4 ? { text: t.slice(2, -2), bold: true } : { text: t, bold: false },
      );
      return { list, parts };
    });
}
