import { useState } from "react";
import { Alert, Linking, Pressable, ScrollView, Text, View } from "react-native";
import { Stack, router } from "expo-router";
import {
  COUPON_POLICY,
  couponCount,
  MAX_BOOKINGS,
  MAX_SELF_QUANTITY,
  periodText,
  policyLines,
  termLabel,
  useCheckout,
  won,
  type CheckoutDraft,
} from "@yeogi/api";
import { color } from "@yeogi/tokens";
import { API_URL } from "../src/config";
import { Badge, Box, Check, f, Field, Footer, Sum } from "../src/form";
import { PAYMENT_PROVIDER, store } from "../src/store";
import { Button } from "../src/ui";

/** 주문서 (Checkout 목업). 예약·쿠폰을 한 번에 결제한다 (BR-89) */
export default function Checkout() {
  const [draft, setDraftState] = useState<CheckoutDraft | null>(() => store.draft());
  const c = useCheckout(draft, store);

  const setDraft = (d: CheckoutDraft) => {
    const empty = !d.coupon && d.bookings.length === 0;
    if (empty) store.clearDraft();
    else store.saveDraft(d);
    setDraftState(empty ? null : d);
  };

  if (!draft) {
    return (
      <View style={{ padding: 48, alignItems: "center", gap: 12 }}>
        <Stack.Screen options={{ title: "주문서" }} />
        <Text style={f.muted}>담긴 상품이 없어요.</Text>
        <View style={{ flexDirection: "row" }}>
          <Button label="상품 보러 가기" variant="ghost" onPress={() => router.replace("/")} />
        </View>
      </View>
    );
  }

  const gift = draft.purpose === "gift";
  const coupon = draft.coupon;
  const pay = async () => {
    const placed = await c.submit();
    if (!placed) return;
    if (PAYMENT_PROVIDER !== "mock") {
      // 앱은 1단계 내부 테스트만 (O-18). 토스 결제 WebView는 스토어 출시(1.5단계) 때 붙인다
      Alert.alert("앱 결제 준비 중", "실결제는 웹에서 해 주세요. 앱 결제창은 스토어 출시 때 열려요.");
      return;
    }
    router.push({ pathname: "/pay/mock", params: { orderId: placed.orderNo, amount: String(placed.amount), orderName: placed.orderName } });
  };

  return (
    <View style={{ flex: 1 }}>
      <Stack.Screen options={{ title: gift ? "선물하기 · 2 / 2 단계" : "주문서" }} />
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ paddingBottom: 24 }}>
        <Box
          title={`주문 상품 ${draft.bookings.length + (coupon ? 1 : 0)}`}
          right={
            !gift && draft.bookings.length < MAX_BOOKINGS ? (
              <Pressable onPress={() => router.push("/booking")}>
                <Text style={f.link}>숙소 예약 추가</Text>
              </Pressable>
            ) : null
          }
        >
          {draft.bookings.map((b, i) => (
            <View key={b.quote.quoteId} style={f.item}>
              <Badge label="예약" />
              <View style={f.row}>
                <Text style={[f.strong, { flex: 1 }]}>
                  {b.quote.itemName} · {b.quote.optionName}
                </Text>
                <Text style={f.price}>{won(b.quote.amount)}</Text>
              </View>
              <Text style={f.muted}>
                {periodText(b.quote.startAt, b.quote.endAt)} · 성인 {b.quote.guests}
              </Text>
              <Pressable onPress={() => setDraft({ ...draft, bookings: draft.bookings.filter((_, j) => j !== i) })}>
                <Text style={[f.link, { alignSelf: "flex-end" }]}>빼기</Text>
              </Pressable>
            </View>
          ))}
          {coupon && (
            <View style={[f.item, { borderBottomWidth: 0 }]}>
              <Badge label="쿠폰" tone="info" />
              <View style={f.row}>
                <Text style={[f.strong, { flex: 1 }]}>{coupon.name}</Text>
                <Text style={f.price}>{won(coupon.unitPrice * couponCount(draft))}</Text>
              </View>
              <View style={f.row}>
                <Text style={f.muted}>
                  {gift ? `선물 ${draft.recipients.length}명` : "나에게"} · 유효 {coupon.validDays}일
                </Text>
                {gift ? (
                  <Pressable onPress={() => router.back()}>
                    <Text style={f.link}>받는 분 수정</Text>
                  </Pressable>
                ) : (
                  <View style={[f.row, { gap: 4 }]}>
                    <Step
                      label="−"
                      a11y="하나 빼기"
                      onPress={() =>
                        coupon.quantity > 1
                          ? setDraft({ ...draft, coupon: { ...coupon, quantity: coupon.quantity - 1 } })
                          : setDraft({ ...draft, coupon: undefined })
                      }
                    />
                    <Text style={[f.strong, { minWidth: 24, textAlign: "center" }]}>{coupon.quantity}</Text>
                    <Step
                      label="+"
                      a11y="하나 더"
                      disabled={coupon.quantity >= MAX_SELF_QUANTITY}
                      onPress={() => setDraft({ ...draft, coupon: { ...coupon, quantity: coupon.quantity + 1 } })}
                    />
                  </View>
                )}
              </View>
            </View>
          )}
        </Box>

        <Box title={gift ? "보내는 분" : draft.bookings.length ? "예약자·받는 분" : "받는 분"}>
          <Field label="이름" value={c.name} maxLength={20} autoComplete="name" onChangeText={c.setName} />
          <Field
            label={draft.bookings.length ? "휴대폰 (예약 확정·쿠폰 문자 수신)" : gift ? "휴대폰 (결제·발송 결과 수신)" : "휴대폰 (쿠폰 문자 수신)"}
            value={c.phone}
            keyboardType="phone-pad"
            autoComplete="tel"
            placeholder="010-1234-5678"
            onChangeText={c.setPhone}
          />
          {!c.verified && (
            <View style={{ flexDirection: "row" }}>
              <Button
                variant="ghost"
                label={c.resendIn > 0 ? `재전송 ${c.resendIn}초` : c.codeSent ? "재전송" : "인증번호 받기"}
                disabled={!c.phoneOk || c.sending || c.resendIn > 0}
                onPress={c.sendCode}
              />
            </View>
          )}
          {c.codeSent && !c.verified && (
            <>
              <Field
                label="인증번호 6자리"
                value={c.code}
                keyboardType="number-pad"
                autoComplete="sms-otp"
                textContentType="oneTimeCode"
                maxLength={6}
                onChangeText={(t) => c.setCode(t.replace(/\D/g, ""))}
              />
              <View style={{ flexDirection: "row" }}>
                <Button label="확인" disabled={c.code.length !== 6 || c.verifying} onPress={c.verify} />
              </View>
            </>
          )}
          {c.verified && <Text style={f.ok}>인증 완료 · 가입 없이 결제할 수 있어요</Text>}
          <Check label="다음에도 자동 입력" checked={c.remember} onPress={() => c.setRemember(!c.remember)} />
        </Box>

        <Box title="결제 수단">
          <View style={{ padding: 12, borderRadius: 12, borderWidth: 2, borderColor: color.primary }}>
            <Text style={f.strong}>{PAYMENT_PROVIDER === "mock" ? "테스트 결제 (개발 환경 · 실제 청구 없음)" : "카드·간편결제 (토스페이먼츠)"}</Text>
          </View>
        </Box>

        <Box>
          {draft.bookings.length > 0 && <Sum label="숙소 (세금·수수료 포함)" value={won(c.totals.booking)} />}
          {coupon && <Sum label="쿠폰" value={won(c.totals.coupon)} />}
          <Sum label="총 결제 금액" value={won(c.totals.total)} total />
        </Box>

        <Box title="취소 규정 요약">
          {draft.bookings.map((b) => (
            <Text key={b.quote.quoteId} style={f.muted}>
              · 숙소: {policyLines(b.quote.cancelPolicy).join(", ")}
            </Text>
          ))}
          {coupon && <Text style={f.muted}>· 쿠폰: {COUPON_POLICY}</Text>}
          {coupon && draft.bookings.length > 0 && <Text style={f.muted}>· 예약과 쿠폰은 따로 취소할 수 있어요</Text>}
        </Box>

        <Box>
          {c.termsError ? (
            <Text style={f.err}>약관을 불러오지 못했어요. 화면을 다시 열어 주세요</Text>
          ) : (
            <>
              <Check strong label="필수 약관 모두 동의" checked={c.allAgreed} onPress={c.toggleAll} />
              <View style={{ paddingLeft: 32, gap: 4 }}>
                {c.required.map((t) => (
                  <View key={t.id} style={f.row}>
                    <View style={{ flex: 1 }}>
                      <Check label={`(필수) ${termLabel(t.kind)}`} checked={c.agreed.has(t.id)} onPress={() => c.toggle(t.id)} />
                    </View>
                    <Pressable onPress={() => Linking.openURL(t.bodyUrl.startsWith("http") ? t.bodyUrl : `${API_URL}${t.bodyUrl}`)}>
                      <Text style={[f.muted, { textDecorationLine: "underline" }]}>보기</Text>
                    </Pressable>
                  </View>
                ))}
                {c.conditions.length > 0 && (
                  <Check
                    label={`(필수) 이용 조건 확인: ${c.conditions.join(" · ")}`}
                    checked={c.agreed.has("conditions")}
                    onPress={() => c.toggle("conditions")}
                  />
                )}
              </View>
            </>
          )}
        </Box>
      </ScrollView>
      <Footer>
        {(c.error || c.problem) && (
          <Text style={f.err} accessibilityRole="alert">
            {c.error ?? c.problem}
          </Text>
        )}
        {!c.error && !c.problem && !c.verified && <Text style={f.muted}>휴대폰 인증을 마치면 결제할 수 있어요</Text>}
        <View style={{ flexDirection: "row" }}>
          <Button label={c.paying ? "주문 만드는 중…" : `${won(c.totals.total)} 결제하기`} disabled={!c.canPay} onPress={pay} />
        </View>
      </Footer>
    </View>
  );
}

function Step({ label, a11y, onPress, disabled }: { label: string; a11y: string; onPress: () => void; disabled?: boolean }) {
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={a11y}
      disabled={disabled}
      onPress={onPress}
      style={{ width: 32, height: 32, borderRadius: 10, borderWidth: 1, borderColor: color.lineStrong, alignItems: "center", justifyContent: "center", opacity: disabled ? 0.4 : 1 }}
    >
      <Text style={f.strong}>{label}</Text>
    </Pressable>
  );
}
