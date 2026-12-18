import { useState } from "react";
import { ScrollView, Text, View } from "react-native";
import { router, useLocalSearchParams } from "expo-router";
import { bookingStatusLabel, errorMessage, newIdempotencyKey, periodText, policyLines, useBooking, useCancelBooking, useCancelPreview, won } from "@yeogi/api";
import { Badge, Box, f, Sum } from "../../src/form";
import { store } from "../../src/store";
import { Button, ErrorState, Loading } from "../../src/ui";

/** 예약 상세·취소 (BR-85·86) */
export default function BookingDetail() {
  const { bookingNo = "" } = useLocalSearchParams<{ bookingNo: string }>();
  const token = store.guest()?.token ?? null;
  const booking = useBooking(bookingNo, token);
  const [asking, setAsking] = useState(false);
  const preview = useCancelPreview(bookingNo, token, asking);
  const cancel = useCancelBooking();
  const [key] = useState(newIdempotencyKey);
  const [done, setDone] = useState<string | null>(null);

  if (!token) return <ErrorState message="휴대폰 번호 인증 후 볼 수 있어요." onRetry={() => router.replace("/trips")} />;
  if (booking.isPending) return <Loading />;
  if (booking.isError) return <ErrorState onRetry={() => booking.refetch()} />;
  const b = booking.data;
  const tone = ["confirmed", "completed"].includes(b.status) ? "done" : ["cancelled", "cancelled_by_supplier", "failed"].includes(b.status) ? "fail" : "warn";
  const Row = ({ k, v }: { k: string; v: string }) => (
    <View style={{ flexDirection: "row", gap: 12 }}>
      <Text style={[f.muted, { width: 72, fontWeight: "600" }]}>{k}</Text>
      <Text style={{ flex: 1, fontSize: 14 }}>{v}</Text>
    </View>
  );

  return (
    <ScrollView contentContainerStyle={{ paddingBottom: 32 }}>
      <View style={f.hero}>
        <Badge label={bookingStatusLabel(b.status)} tone={tone} />
        <Text style={f.h1}>{b.itemName}</Text>
        <Text style={f.muted}>
          {b.optionName} · {b.kind === "car" ? "운전자" : "성인"} {b.guests}
        </Text>
      </View>
      <Box>
        <Row k="이용 기간" v={periodText(b.startAt, b.endAt)} />
        <Row k="예약번호" v={b.supplierRef && b.supplierRef !== b.bookingNo ? `${b.bookingNo} · 숙소 확인번호 ${b.supplierRef}` : b.bookingNo} />
        <Row k={b.kind === "car" ? "운전자" : "투숙객"} v={`${b.guestName ?? "-"} · ${b.guestPhoneMasked}`} />
        <Row k="결제 금액" v={won(b.amount)} />
        <Row k="취소 규정" v={policyLines(b.cancelPolicy).join(", ")} />
        <Row k="주문" v={b.orderNo} />
      </Box>
      {b.displayStatus === "cancelling" && (
        <View style={f.note}>
          <Text style={f.muted}>취소를 처리하고 있어요. 끝나면 문자로 알려드려요.</Text>
        </View>
      )}
      {done && (
        <View style={f.note}>
          <Text style={f.muted}>{done}</Text>
        </View>
      )}
      {b.actions.includes("cancel") && !asking && (
        <Box>
          <View style={{ flexDirection: "row" }}>
            <Button label="예약 취소" variant="ghost" onPress={() => setAsking(true)} />
          </View>
        </Box>
      )}
      {asking && (
        <Box title="예약을 취소할까요?">
          {preview.isPending ? (
            <Text style={f.muted}>환불 금액을 계산하고 있어요…</Text>
          ) : preview.isError ? (
            <Text style={f.err}>{errorMessage(preview.error)}</Text>
          ) : preview.data.cancellable ? (
            <>
              <Sum label="결제 금액" value={won(preview.data.amount)} />
              <Sum
                label={`환불 금액 (${preview.data.refundRateBps >= 10000 ? "전액" : `${preview.data.refundRateBps / 100}%`})`}
                value={won(preview.data.refundAmount)}
                total
              />
              <Text style={f.muted}>결제한 카드로 돌아가요 · {preview.data.expectedBy}</Text>
              {cancel.isError && <Text style={f.err}>{errorMessage(cancel.error)}</Text>}
              <View style={{ flexDirection: "row" }}>
                <Button
                  label={cancel.isPending ? "취소하는 중…" : `${won(preview.data.refundAmount)} 환불받고 취소`}
                  disabled={cancel.isPending}
                  onPress={async () => {
                    const r = await cancel.mutateAsync({ bookingNo, token, idempotencyKey: key }).catch(() => null);
                    if (r) {
                      setAsking(false);
                      setDone(`취소를 접수했어요. ${won(r.refundAmount)}을 환불해 드려요.`);
                    }
                  }}
                />
              </View>
              <View style={{ flexDirection: "row" }}>
                <Button label="그대로 둘게요" variant="ghost" onPress={() => setAsking(false)} />
              </View>
            </>
          ) : (
            <Text style={f.err}>{preview.data.disabledReason ?? "지금은 취소할 수 없어요"}</Text>
          )}
        </Box>
      )}
    </ScrollView>
  );
}
