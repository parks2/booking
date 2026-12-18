import { useEffect, useState } from "react";
import { Text, View } from "react-native";
import { Stack, router, useLocalSearchParams } from "expo-router";
import { newIdempotencyKey, usePaymentReturn, won } from "@yeogi/api";
import { Badge, f } from "../../src/form";
import { store } from "../../src/store";
import { Button } from "../../src/ui";

/** 개발용 가짜 결제창 (PAYMENT_PROVIDER=mock). 승인하면 웹 /pay/success와 같은 승인 절차를 탄다 */
export default function MockPay() {
  const q = useLocalSearchParams<{ orderId: string; amount: string; orderName: string }>();
  const [approved, setApproved] = useState<string | null>(null);
  if (approved) return <Confirm orderId={q.orderId} amount={Number(q.amount)} paymentKey={approved} />;
  return (
    <View style={[f.box, { marginTop: 40, gap: 12 }]}>
      <Stack.Screen options={{ title: "테스트 결제", headerBackVisible: false }} />
      <Badge label="개발 환경 · 테스트 결제" tone="warn" />
      <Text style={f.h1}>{q.orderName}</Text>
      <Text style={[f.h1, { fontSize: 26, fontWeight: "800" }]}>{won(Number(q.amount))}</Text>
      <Text style={f.muted}>주문번호 {q.orderId}. 실제 카드사로 가지 않아요.</Text>
      <View style={{ flexDirection: "row" }}>
        <Button label="결제 승인" onPress={() => setApproved(`mock_${newIdempotencyKey()}`)} />
      </View>
      <View style={{ flexDirection: "row" }}>
        <Button
          label="취소"
          variant="ghost"
          onPress={() => {
            router.back();
          }}
        />
      </View>
    </View>
  );
}

function Confirm(ret: { orderId: string; amount: number; paymentKey: string }) {
  const { state, retry } = usePaymentReturn(ret, store);
  const doneNo = state.step === "done" ? state.orderNo : null;
  useEffect(() => {
    // 결제 화면을 스택에서 빼고 결과 화면으로
    if (doneNo) router.replace(`/orders/${doneNo}?paid=1`);
  }, [doneNo]);
  return (
    <View style={{ padding: 48, alignItems: "center", gap: 12 }}>
      <Stack.Screen options={{ title: "결제", headerBackVisible: false }} />
      {state.step === "error" ? (
        <>
          <Text style={f.err}>{state.message}</Text>
          <View style={{ flexDirection: "row" }}>
            {state.retry ? (
              <Button label="다시 시도" variant="ghost" onPress={retry} />
            ) : (
              <Button label="주문서로 돌아가기" variant="ghost" onPress={() => router.dismissTo("/checkout")} />
            )}
          </View>
        </>
      ) : (
        <Text style={f.muted}>결제를 확인하고 있어요…</Text>
      )}
    </View>
  );
}
