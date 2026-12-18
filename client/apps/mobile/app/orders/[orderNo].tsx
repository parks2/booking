import { ScrollView, Text, View } from "react-native";
import { Stack, router, useLocalSearchParams } from "expo-router";
import { bookingPending, bookingStatusLabel, deliveryLabel, periodText, useOrder, won, type OrderView } from "@yeogi/api";
import { color } from "@yeogi/tokens";
import { Badge, f, Footer } from "../../src/form";
import { store } from "../../src/store";
import { Button, ErrorState, Loading } from "../../src/ui";

const tone = (s: string) => (s === "confirmed" || s === "delivered" ? "done" : s === "failed" || s === "expired" ? "fail" : "warn");

/** 결제 후: 확정 대기 예약이 있으면 ConfirmWait, 없으면 Complete. 2초마다 다시 읽는다 */
export default function OrderDone() {
  const { orderNo = "" } = useLocalSearchParams<{ orderNo: string }>();
  const token = store.orderToken(orderNo) ?? store.guest()?.token ?? null;
  const order = useOrder(orderNo, token);

  if (!token) return <ErrorState message="이 기기에서는 주문을 볼 수 없어요. 문자로 안내드려요." />;
  if (order.isPending) return <Loading />;
  if (order.isError) return <ErrorState onRetry={() => order.refetch()} />;
  const o = order.data;
  const waiting = o.paymentStatus === "confirming" || o.bookings.some((b) => bookingPending(b.status));
  return (
    <View style={{ flex: 1 }}>
      <Stack.Screen options={{ title: waiting ? "예약 확정 중" : "주문 완료", headerBackVisible: false, gestureEnabled: false }} />
      <ScrollView contentContainerStyle={{ paddingBottom: 24 }}>{waiting ? <ConfirmWait o={o} /> : <Complete o={o} />}</ScrollView>
      <Footer>
        <View style={{ flexDirection: "row", gap: 8 }}>
          <Button label="홈으로" variant="ghost" onPress={() => router.dismissTo("/")} />
          <Button label="내 이용권에서 보기" onPress={() => router.dismissTo("/trips")} />
        </View>
      </Footer>
    </View>
  );
}

function ConfirmWait({ o }: { o: OrderView }) {
  const paying = o.paymentStatus === "confirming";
  const b = o.bookings.find((x) => bookingPending(x.status));
  const approval = b?.status === "awaiting_approval";
  const steps: [string, "done" | "now" | "", string][] = [
    ["결제", paying ? "now" : "done", paying ? "확인 중" : "완료"],
    ["숙소에 예약 요청", paying ? "" : "done", paying ? "" : "완료"],
    [approval ? "숙소 승인" : "숙소 확정", paying ? "" : "now", paying ? "" : "기다리는 중"],
    ["확정 문자 발송", "", ""],
  ];
  return (
    <>
      <View style={f.hero} accessibilityLiveRegion="polite">
        <Badge label="확정 중" tone="warn" />
        <Text style={f.h1}>
          {paying ? "결제를 확인하고 있어요" : approval ? "결제 완료, 숙소가 예약을 확인하고 있어요" : "결제 완료, 숙소에 예약을 확정하는 중이에요"}
        </Text>
        <Text style={f.muted}>{approval ? "숙소가 30분 안에 승인해요." : "보통 1분 안에 끝나요."} 이 화면을 닫아도 확정되면 문자로 알려드려요.</Text>
      </View>
      <View style={f.box}>
        {steps.map(([label, st, note]) => (
          <View key={label} style={f.row}>
            <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
              <View style={{ width: 12, height: 12, borderRadius: 6, backgroundColor: st === "done" ? color.primary : st === "now" ? color.urgent : color.lineStrong }} />
              <Text style={{ color: color.ink }}>{label}</Text>
            </View>
            <Text style={f.muted}>{note}</Text>
          </View>
        ))}
      </View>
      {b && (
        <View style={f.box}>
          <Text style={f.strong}>
            {b.itemName} · {b.optionName}
          </Text>
          <Text style={f.muted}>{periodText(b.startAt, b.endAt)}</Text>
        </View>
      )}
      <View style={f.note}>
        <Text style={f.muted}>
          <Text style={{ fontWeight: "700", color: color.ink }}>확정이 안 되면? </Text>
          숙소 객실이 마감되면 결제한 {won(b?.amount ?? o.total)}을 자동으로 전액 취소해 드려요. 따로 신청할 필요 없어요. 30분 넘게 확정이 안 되면
          고객센터에서 먼저 연락드려요.
        </Text>
      </View>
    </>
  );
}

function Complete({ o }: { o: OrderView }) {
  const coupon = o.items.find((i) => i.productId);
  const last = o.bookings.length + o.recipients.length - 1;
  const itemStyle = (i: number) => [f.item, i === last && { borderBottomWidth: 0 }];
  const refunded = o.refunds.filter((r) => r.kind === "booking_failed").reduce((s, r) => s + r.refundAmount, 0);
  return (
    <>
      <View style={f.hero} accessibilityLiveRegion="polite">
        <Text style={f.h1}>{o.status === "failed" ? "주문을 완료하지 못했어요" : "결제가 완료됐어요"}</Text>
        <Text style={f.muted}>
          주문번호 {o.orderNo} · {won(o.total)}
        </Text>
      </View>
      <View style={f.box}>
        {o.bookings.map((b, i) => (
          <View key={b.bookingNo} style={itemStyle(i)}>
            <View style={f.row}>
              <Text style={f.muted}>예약 {b.bookingNo}</Text>
              <Badge label={bookingStatusLabel(b.status)} tone={tone(b.status)} />
            </View>
            <Text style={f.strong}>
              {b.itemName} · {b.optionName}
            </Text>
            <Text style={f.muted}>{periodText(b.startAt, b.endAt)}</Text>
          </View>
        ))}
        {o.recipients.map((r, i) => (
          <View key={r.couponId ?? i} style={itemStyle(o.bookings.length + i)}>
            <View style={f.row}>
              <Text style={f.muted}>쿠폰</Text>
              <Badge label={deliveryLabel(r.delivery)} tone={tone(r.delivery)} />
            </View>
            <Text style={f.strong}>{coupon?.productName}</Text>
            <Text style={f.muted}>
              {r.recipientMasked}로 {r.delivery === "delivered" ? "문자를 보냈어요" : r.delivery === "failed" ? "문자를 보내지 못했어요" : "문자 보내는 중"}
            </Text>
          </View>
        ))}
      </View>
      {refunded > 0 && (
        <View style={f.note}>
          <Text style={f.muted}>확정되지 않은 예약은 전액 취소했어요. {won(refunded)}이 결제 수단으로 돌아가요 (카드사에 따라 3~5영업일).</Text>
        </View>
      )}
      <View style={f.note}>
        <Text style={f.muted}>
          확정 문자와 쿠폰은 카카오 알림톡으로, 안 되면 문자로 보내드려요. 가입하지 않아도 '휴대폰 번호로 주문 조회'에서 언제든 다시 볼 수 있어요.
        </Text>
      </View>
    </>
  );
}
