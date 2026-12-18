import { useState } from "react";
import { Image, ScrollView, StyleSheet, Text, View } from "react-native";
import { imageUri, richLines, type ProductDetail } from "@yeogi/api";
import { color, radius } from "@yeogi/tokens";
import { Thumb } from "./ui";

/** 글 블록: 굵게·목록만 */
function Rich({ text }: { text: string }) {
  return (
    <View style={{ gap: 4 }}>
      {richLines(text).map((l, i) => (
        <Text key={i} style={s.text}>
          {l.list ? "• " : ""}
          {l.parts.map((p, j) => (
            <Text key={j} style={p.bold ? { fontWeight: "700" } : undefined}>{p.text}</Text>
          ))}
        </Text>
      ))}
    </View>
  );
}

/** 상세 이미지: 원본 비율대로 가로를 꽉 채운다. 못 읽으면 회색 슬롯 */
function BlockImage({ url, alt }: { url?: string | null; alt: string }) {
  const uri = imageUri(url);
  const [ratio, setRatio] = useState(4 / 3);
  const [failed, setFailed] = useState(false);
  if (!uri || failed) return <Thumb url={null} style={{ width: "100%", aspectRatio: 4 / 3, borderRadius: radius.card }} />;
  return (
    <Image
      source={{ uri }}
      accessibilityLabel={alt}
      style={{ width: "100%", aspectRatio: ratio, borderRadius: radius.card, backgroundColor: color.placeholder }}
      onLoad={(e) => {
        const { width, height } = e.nativeEvent.source;
        if (width > 0 && height > 0) setRatio(width / height);
      }}
      onError={() => setFailed(true)}
    />
  );
}

/** 대표 이미지 다음에 넘겨 보는 추가 이미지 */
export function Gallery({ urls }: { urls: string[] }) {
  if (urls.length === 0) return null;
  return (
    <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ gap: 8, paddingHorizontal: 20, paddingTop: 8 }}
      accessibilityLabel="추가 사진">
      {urls.map((u) => (
        <Thumb key={u} url={u} style={{ width: 150, aspectRatio: 4 / 3, borderRadius: radius.card }} />
      ))}
    </ScrollView>
  );
}

/** 상품 상세 블록 (이미지·글·안내 상자, BR-78) */
export function DetailBlocks({ blocks }: { blocks: ProductDetail["detailBlocks"] }) {
  if (blocks.length === 0) return null;
  return (
    <View style={{ gap: 14, paddingHorizontal: 20, paddingTop: 20 }}>
      {blocks.map((b, i) =>
        b.type === "image" ? (
          <BlockImage key={i} url={b.url} alt={b.alt ?? ""} />
        ) : b.type === "notice" ? (
          <View key={i} style={s.notice}>
            {b.title ? <Text style={[s.text, { fontWeight: "700" }]}>{b.title}</Text> : null}
            <Rich text={b.text ?? ""} />
          </View>
        ) : (
          <Rich key={i} text={b.text ?? ""} />
        ),
      )}
    </View>
  );
}

const s = StyleSheet.create({
  text: { fontSize: 15, lineHeight: 23, color: color.ink },
  notice: { backgroundColor: color.surfaceMuted, borderRadius: radius.card, padding: 14, gap: 4 },
});
