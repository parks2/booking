/** "2026-12-24" → "12.24(목)" */
export function fmtDate(d: string) {
  const [y = 2000, m = 1, day = 1] = d.split("-").map(Number);
  const w = "일월화수목금토"[new Date(Date.UTC(y, m - 1, day)).getUTCDay()];
  return `${m}.${day}(${w})`;
}

/** 승인 마감까지 남은 시간 */
export function untilText(at: string, now = Date.now()) {
  const min = Math.floor((new Date(at).getTime() - now) / 60000);
  if (min <= 0) return "마감 지남";
  if (min < 60) return `${min}분 안에 승인`;
  return `${Math.floor(min / 60)}시간 ${min % 60}분 안에 승인`;
}

export function fmtTime(at: string) {
  return new Date(at).toLocaleString("ko-KR", { timeZone: "Asia/Seoul", month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });
}

const REASONS: Record<string, string> = {
  confirmed: "확정",
  checked_in: "체크인 처리",
  no_show_reported: "노쇼 신고",
  no_show_confirmed: "노쇼 확정 (운영팀)",
  no_show_rejected: "노쇼 아님 (운영팀)",
  checkout_passed: "이용 완료",
  approval_timeout: "승인 마감 지나 자동 취소",
  "merchant_rejected:full": "거절 — 객실 없음",
  "merchant_rejected:facility": "거절 — 시설 문제",
  "merchant_rejected:other": "거절 — 기타",
  merchant_rejected: "거절",
};
export function historyText(toStatus: string, reason?: string | null) {
  if (reason && REASONS[reason]) return REASONS[reason];
  const s: Record<string, string> = { awaiting_approval: "승인 요청", confirmed: "확정", cancelled: "취소", cancel_requested: "취소 요청", failed: "실패", completed: "이용 완료", no_show: "노쇼" };
  return s[toStatus] ?? toStatus;
}
