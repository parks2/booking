import { useEffect, useRef, useState } from "react";

type Detector = { detect(src: CanvasImageSource): Promise<{ rawValue: string }[]> };
type DetectorCtor = new (o: { formats: string[] }) => Detector;

/** 브라우저가 바코드 인식을 지원하는지 (Chrome Android 등). 없으면 번호 입력만 */
export function canScan(): boolean {
  return typeof window !== "undefined" && "BarcodeDetector" in window && !!navigator.mediaDevices?.getUserMedia;
}

/** 카메라로 쿠폰 QR·바코드를 읽어 숫자를 돌려준다. 읽으면 카메라를 끈다 */
export function Scanner({ onCode, onClose }: { onCode: (code: string) => void; onClose: () => void }) {
  const video = useRef<HTMLVideoElement>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    let stream: MediaStream | null = null;
    let stop = false;
    const Ctor = (window as unknown as { BarcodeDetector: DetectorCtor }).BarcodeDetector;
    const det = new Ctor({ formats: ["qr_code", "code_128"] });
    (async () => {
      try {
        stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: "environment" } });
        if (!video.current) return;
        video.current.srcObject = stream;
        await video.current.play();
        while (!stop) {
          const found = await det.detect(video.current).catch(() => []);
          const digits = found.map((f) => f.rawValue.replace(/\D/g, "")).find((d) => d.length === 12);
          if (digits) {
            onCode(digits);
            return;
          }
          await new Promise((r) => setTimeout(r, 250));
        }
      } catch {
        setErr("카메라를 쓸 수 없어요. 브라우저에서 카메라 권한을 허용하거나 번호를 직접 입력해 주세요.");
      }
    })();
    return () => {
      stop = true;
      stream?.getTracks().forEach((t) => t.stop());
    };
  }, [onCode]);
  return (
    <div className="scanner stack">
      {err ? <p className="err">{err}</p> : <video ref={video} playsInline muted aria-label="카메라 미리보기" />}
      <button type="button" className="btn" onClick={onClose}>카메라 닫기</button>
    </div>
  );
}
