import { Pressable, ScrollView, Text, View } from "react-native";
import { router } from "expo-router";
import { kstText, orderStatusLabel, useMyOrders, usePhoneAuth, won } from "@yeogi/api";
import { Badge, f } from "../../src/form";
import { PhoneGate, SignedAs } from "../../src/PhoneGate";
import { store } from "../../src/store";
import { ErrorState, Loading } from "../../src/ui";

const tone = (s: string) => (s === "paid" ? "done" : s === "pending_payment" || s === "partially_refunded" ? "warn" : "fail");

/** 휴대폰 번호로 주문 조회 — 내가 산 주문 (선물 포함) */
export default function Orders() {
  const auth = usePhoneAuth(store);
  const orders = useMyOrders(auth.guest?.token);
  if (!auth.guest) {
    return (
      <ScrollView keyboardShouldPersistTaps="handled">
        <PhoneGate auth={auth} title="휴대폰 번호로 주문 조회" lead="주문할 때 쓴 번호로 인증하면 주문 내역과 취소를 볼 수 있어요." />
      </ScrollView>
    );
  }
  if (orders.isPending) return <Loading />;
  if (orders.isError) {
    return (orders.error as { status?: number }).status === 401 ? (
      <ErrorState message="인증 시간이 지났어요." onRetry={auth.signOut} />
    ) : (
      <ErrorState onRetry={() => orders.refetch()} />
    );
  }
  return (
    <ScrollView contentContainerStyle={{ paddingBottom: 24 }}>
      <SignedAs auth={auth} />
      {orders.data.length === 0 && <ErrorState message="이 번호로 한 주문이 없어요." />}
      {orders.data.map((o) => (
        <Pressable key={o.orderNo} accessibilityRole="link" onPress={() => router.push(`/orders/${o.orderNo}`)} style={f.box}>
          <View style={f.row}>
            <Text style={f.muted}>
              {kstText(o.createdAt, false)} · {o.orderNo}
            </Text>
            <Badge label={orderStatusLabel(o.status)} tone={tone(o.status)} />
          </View>
          <Text style={f.strong}>{o.title}</Text>
          <View style={f.row}>
            <Text style={f.muted}>
              {[o.bookingCount ? `예약 ${o.bookingCount}` : null, o.purpose === "gift" ? `선물 ${o.recipientCount}명` : o.couponCount ? `쿠폰 ${o.couponCount}장` : null]
                .filter(Boolean)
                .join(" · ")}
            </Text>
            <Text style={f.price}>
              {won(o.total)}
              {o.refundedTotal > 0 ? ` (환불 ${won(o.refundedTotal)})` : ""}
            </Text>
          </View>
        </Pressable>
      ))}
    </ScrollView>
  );
}
