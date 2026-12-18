import { barRuns, code128Modules, CODE128_QUIET, qrModules, QR_QUIET } from "@yeogi/api";

type Props = { format: string; value: string };

/**
 * 매장 스캐너용 바코드 (SVG). 흰 바탕·여백은 스캔에 필요하므로 테마와 상관없이 고정한다.
 * 화면 밝기가 낮으면 잘 안 읽혀서 위에 안내를 둔다. 못 그리면 아무것도 그리지 않는다(번호로 사용).
 */
export function Barcode({ format, value }: Props) {
  if (format === "QR") {
    const q = qrModules(value);
    if (!q) return null;
    const n = q.length + QR_QUIET * 2;
    return (
      <svg className="barcode qr" viewBox={`0 0 ${n} ${n}`} role="img" aria-label="쿠폰 QR 코드" shapeRendering="crispEdges">
        <rect width={n} height={n} fill="#fff" />
        <path
          fill="#000"
          d={q.flatMap((row, r) => barRuns(row).map(([c, w]) => `M${c + QR_QUIET} ${r + QR_QUIET}h${w}v1h-${w}z`)).join("")}
        />
      </svg>
    );
  }
  const m = code128Modules(value);
  if (!m) return null;
  const h = Math.max(40, Math.round((m.length - CODE128_QUIET * 2) * 0.35));
  return (
    <svg className="barcode" viewBox={`0 0 ${m.length} ${h}`} preserveAspectRatio="none" role="img" aria-label="쿠폰 바코드" shapeRendering="crispEdges">
      <rect width={m.length} height={h} fill="#fff" />
      <path fill="#000" d={barRuns(m).map(([x, w]) => `M${x} 0h${w}v${h}h-${w}z`).join("")} />
    </svg>
  );
}
