import { ScrollView, StyleSheet, Text, View } from "react-native";
import { router, useLocalSearchParams } from "expo-router";
import { SafeAreaView } from "react-native-safe-area-context";
import { kindLabel, useProduct, won } from "@yeogi/api";
import { color, radius } from "@yeogi/tokens";
import { Button, ErrorState, Loading, Thumb } from "../../src/ui";
import { store } from "../../src/store";
import { DetailBlocks, Gallery } from "../../src/DetailBlocks";

export default function ProductDetail() {
  const { id } = useLocalSearchParams<{ id: string }>();
  const product = useProduct(id ?? "");

  if (product.isPending) return <Loading />;
  if (product.isError) {
    const notFound = (product.error as { status?: number }).status === 404;
    return notFound ? (
      <ErrorState message="판매가 끝났거나 없는 상품이에요." />
    ) : (
      <ErrorState onRetry={() => product.refetch()} />
    );
  }
  const p = product.data;
  // 나에게 구매: 이미 담은 예약은 그대로 두고 쿠폰을 담는다 (BR-89)
  const buySelf = () => {
    const d = store.draft();
    store.saveDraft({
      purpose: "self",
      coupon: { productId: p.id, name: p.name, brand: p.brand, unitPrice: p.salePrice, validDays: p.validDays, quantity: 1 },
      bookings: d?.purpose === "self" ? d.bookings : [],
      recipients: [],
    });
    router.push("/checkout");
  };

  return (
    <View style={{ flex: 1 }}>
      <ScrollView contentContainerStyle={{ paddingBottom: 24 }}>
        <Thumb url={p.imageUrl} style={{ aspectRatio: 1 / 0.8 }} />
        <Gallery urls={p.gallery} />
        <View style={s.pad}>
          <Text style={s.badge}>쿠폰 · 날짜 예약 없이 기간 안에 사용 · {kindLabel(p.kind)}</Text>
          <Text style={s.muted}>
            {p.brand}
            {p.regionName ? ` · ${p.regionName}` : ""}
          </Text>
          <Text style={s.title}>{p.name}</Text>
          {p.summary ? <Text style={s.muted}>{p.summary}</Text> : null}
          <Text style={s.price}>
            {p.discountPercent > 0 && <Text style={{ color: color.urgent }}>{p.discountPercent}% </Text>}
            {won(p.salePrice)}
            {p.discountPercent > 0 && <Text style={s.strike}> {won(p.listPrice)}</Text>}
          </Text>
          <Text style={[s.muted, { fontSize: 13 }]}>총액이에요. 추가 수수료 없음</Text>
        </View>
        <View style={s.info}>
          <Row label="유효기간" value={`구매일부터 ${p.validDays}일`} />
          <Row label="사용 방법" value={p.usageGuide} />
          {p.merchant && <Row label="사용처" value={`${p.merchant.name}\n${p.merchant.address}`} />}
          <Row label="취소·환불" value={p.refundPolicy} />
          {p.notices ? <Row label="유의사항" value={p.notices} /> : null}
        </View>
        {p.description ? <Text style={[s.pad, { fontSize: 15, color: color.ink }]}>{p.description}</Text> : null}
        <DetailBlocks blocks={p.detailBlocks} />
      </ScrollView>
      <SafeAreaView edges={["bottom"]} style={s.buy}>
        {p.soldOut ? (
          <Button label="품절됐어요" disabled />
        ) : (
          <>
            <Button label="나에게 구매" variant="ghost" onPress={buySelf} />
            <Button label="선물하기" onPress={() => router.push(`/gift/${p.id}`)} />
          </>
        )}
      </SafeAreaView>
    </View>
  );
}

function Row({ label, value }: { label: string; value: string }) {
  return (
    <View style={{ flexDirection: "row", gap: 12 }}>
      <Text style={s.rowLabel}>{label}</Text>
      <Text style={{ flex: 1, color: color.ink, fontSize: 14 }}>{value}</Text>
    </View>
  );
}

const s = StyleSheet.create({
  pad: { paddingHorizontal: 20, paddingTop: 16, gap: 4 },
  badge: {
    alignSelf: "flex-start",
    fontSize: 12,
    fontWeight: "600",
    color: color.primaryInk,
    backgroundColor: color.primarySoft,
    borderRadius: radius.chip,
    paddingHorizontal: 8,
    paddingVertical: 2,
    overflow: "hidden",
  },
  muted: { color: color.inkMuted },
  title: { fontSize: 22, fontWeight: "700", color: color.ink },
  price: { fontSize: 26, fontWeight: "800", color: color.ink, marginTop: 8 },
  strike: { fontSize: 14, fontWeight: "400", color: color.inkMuted, textDecorationLine: "line-through" },
  info: {
    margin: 20,
    marginBottom: 0,
    padding: 16,
    gap: 12,
    backgroundColor: color.surface,
    borderRadius: radius.card,
    borderWidth: 1,
    borderColor: color.line,
  },
  rowLabel: { width: 76, color: color.inkMuted, fontWeight: "600", fontSize: 14 },
  buy: {
    flexDirection: "row",
    gap: 8,
    paddingHorizontal: 16,
    paddingTop: 12,
    backgroundColor: color.surface,
    borderTopWidth: 1,
    borderTopColor: color.line,
  },
});
