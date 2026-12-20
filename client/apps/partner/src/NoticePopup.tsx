import { Link } from "react-router-dom";
import { errorMessage, useNoticeAck, useNoticeStream, useUnackedNotices } from "@yeogi/api";

/**
 * 가맹점 안내 팝업 (BR-112·113): 실시간(SSE)으로 받고, 끊기면 30초 폴링.
 * 가장 오래된 안내부터 한 장씩. 한 명이 확인하면 이 가맹점 모든 화면에서 닫힌다
 */
export function NoticePopup() {
  const live = useNoticeStream(true);
  const q = useUnackedNotices(!live);
  const ack = useNoticeAck();
  const n = q.data?.items[0];
  if (!n) return null;
  const more = (q.data?.total ?? 1) - 1;
  return (
    <div className="popup-backdrop">
      <section className="popup stack" role="alertdialog" aria-modal="true" aria-labelledby="notice-title" aria-describedby="notice-body">
        <span className="small muted">
          새 안내{more > 0 && ` · 뒤에 ${more}건 더`} · {new Date(n.createdAt).toLocaleTimeString("ko-KR", { timeZone: "Asia/Seoul", hour: "2-digit", minute: "2-digit" })}
        </span>
        <h2 id="notice-title" style={{ margin: 0 }}>{n.title}</h2>
        <p id="notice-body" style={{ margin: 0, whiteSpace: "pre-line" }}>{n.body}</p>
        {ack.isError && <p className="err" role="alert">{errorMessage(ack.error)}</p>}
        <div className="row" style={{ gap: 8 }}>
          {n.bookingNo && (
            <Link to={`/bookings/${n.bookingNo}`} className="btn primary" style={{ flex: 1, display: "inline-flex", alignItems: "center", justifyContent: "center" }} onClick={() => ack.mutate(n.id)}>
              예약 보기
            </Link>
          )}
          <button className={`btn${n.bookingNo ? "" : " primary"}`} style={{ flex: 1 }} disabled={ack.isPending} onClick={() => ack.mutate(n.id)} autoFocus>
            확인
          </button>
        </div>
        {!live && <span className="small muted">실시간 연결이 끊겨 30초마다 확인하고 있어요.</span>}
      </section>
    </div>
  );
}
