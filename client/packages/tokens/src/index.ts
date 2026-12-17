// 디자인 토큰 — design/tokens/tokens.json v0.1과 같은 값. 웹(CSS 변수)과 앱(StyleSheet)이 함께 쓴다.
export const color = {
  primary: "#0E7C66",
  primarySoft: "#E3F2EE",
  primaryInk: "#0A5A4A",
  urgent: "#B5521F",
  urgentSoft: "#FDEEE4",
  urgentInk: "#9A4318",
  infoSoft: "#E8EEF8",
  infoInk: "#2B4C86",
  danger: "#B42318",
  dangerSoft: "#FBE9E7",
  ink: "#1C1B19",
  inkMuted: "#5C5852",
  ground: "#FBF8F3",
  surface: "#FFFFFF",
  surfaceMuted: "#F3EFE8",
  placeholder: "#E7E1D8",
  line: "#E7E1D8",
  lineStrong: "#D9D2C7",
} as const;

export const radius = { chip: 6, input: 12, button: 14, card: 18, hero: 22, pill: 999 } as const;

export const font = {
  display: { size: 28, weight: "800" },
  title: { size: 20, weight: "700" },
  body: { size: 16, weight: "400", lineHeight: 1.6 },
  caption: { size: 13, weight: "500" },
} as const;

export const size = { touchMin: 44, button: 52, buttonLarge: 56, tabBar: 72, screen: 390 } as const;

/** 하단 탭 5개 (D7) */
export const tabs = [
  { key: "home", label: "홈" },
  { key: "booking", label: "예약" },
  { key: "gift", label: "쿠폰·선물" },
  { key: "trips", label: "내 이용권" },
  { key: "my", label: "마이" },
] as const;
export type TabKey = (typeof tabs)[number]["key"];

/** 웹용 CSS 변수 (:root에 넣는다) */
export function cssVariables(): string {
  const toKebab = (s: string) => s.replace(/[A-Z]/g, (m) => `-${m.toLowerCase()}`);
  const lines = [
    ...Object.entries(color).map(([k, v]) => `--color-${toKebab(k)}: ${v};`),
    ...Object.entries(radius).map(([k, v]) => `--radius-${k}: ${v}px;`),
  ];
  return `:root{${lines.join("")}}`;
}
