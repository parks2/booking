import { useEffect, useState } from "react";

/** 사진을 못 불러오면 깨진 아이콘 대신 빈 칸을 보여 준다. */
export function Img({ src, alt, className, empty }: { src: string | null; alt: string; className?: string; empty?: React.ReactNode }) {
  const [failed, setFailed] = useState(false);
  useEffect(() => setFailed(false), [src]);
  if (!src || failed) return <>{empty ?? <div className={className} />}</>;
  return <img className={className} src={src} alt={alt} onError={() => setFailed(true)} />;
}
