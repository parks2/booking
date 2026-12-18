import { useState } from "react";
import { Pressable, ScrollView, Text, View } from "react-native";
import { router } from "expo-router";
import { SafeAreaView } from "react-native-safe-area-context";
import {
  errorMessage,
  kstDateAfter,
  kstText,
  MAX_BOOKINGS,
  nights,
  policyLines,
  useQuote,
  useStays,
  won,
  type CheckoutDraft,
  type OfferView,
  type QuoteView,
  type StayQuery,
} from "@yeogi/api";
import { color } from "@yeogi/tokens";
import { Badge, Box, Chip, f } from "../../src/form";
import { store } from "../../src/store";
import { Button, ErrorState, Loading } from "../../src/ui";

const REGIONS = [
  { code: "", label: "전체" },
  { code: "gangwon", label: "강원" },
  { code: "jeju", label: "제주" },
  { code: "seoul", label: "서울" },
];

function withBooking(quote: QuoteView): CheckoutDraft {
  const d = store.draft();
  const base: CheckoutDraft = d && d.purpose === "self" ? d : { purpose: "self", bookings: [], recipients: [] };
  return { ...base, bookings: [...base.bookings.filter((b) => b.quote.quoteId !== quote.quoteId), { quote }].slice(-MAX_BOOKINGS) };
}

/** 예약 탭 — 숙소 검색 → 견적 → 주문서. 앱은 날짜 고르개 대신 하루씩 옮긴다 (의존성 없이) */
export default function Booking() {
  const [offset, setOffset] = useState(7);
  const [n, setN] = useState(1);
  const [adults, setAdults] = useState(2);
  const [region, setRegion] = useState("");
  const [query, setQuery] = useState<StayQuery | null>(null);
  const stays = useStays(query && { ...query, region: query.region || undefined });
  const quote = useQuote();
  const [changed, setChanged] = useState<{ quote: QuoteView; seen: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const checkIn = kstDateAfter(offset);
  const checkOut = kstDateAfter(offset + n);

  const pick = async (o: OfferView) => {
    if (!query) return;
    setError(null);
    try {
      const q = await quote.mutateAsync({ offerId: o.offerId, checkIn: query.checkIn, checkOut: query.checkOut, adults: query.adults, expectedAmount: o.amount });
      if (q.changed) return setChanged({ quote: q, seen: o.amount });
      store.saveDraft(withBooking(q));
      router.push("/checkout");
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  if (changed) {
    const diff = changed.quote.amount - changed.seen;
    return (
      <SafeAreaView edges={["top"]} style={{ flex: 1 }}>
        <ScrollView>
          <View style={f.hero}>
            <Badge label="가격 변경" tone="warn" />
            <Text style={f.h1}>숙소 가격이 바뀌었어요</Text>
            <Text style={f.muted}>숙소에서 방금 요금을 바꿨어요. 아직 결제되지 않았어요.</Text>
          </View>
          <Box title={`${changed.quote.itemName} · ${changed.quote.optionName}`}>
            <View style={f.row}>
              <Text style={[f.muted, { textDecorationLine: "line-through" }]}>처음 본 가격 {won(changed.seen)}</Text>
              <Text style={[f.price, { color: color.urgentInk }]}>
                지금 {won(changed.quote.amount)} ({diff > 0 ? "+" : "−"}
                {won(Math.abs(diff))})
              </Text>
            </View>
            <Text style={f.muted}>취소 규정은 그대로예요 · {policyLines(changed.quote.cancelPolicy).join(", ")}</Text>
            <View style={{ flexDirection: "row" }}>
              <Button
                label={`${won(changed.quote.amount)}으로 예약 담기`}
                onPress={() => {
                  store.saveDraft(withBooking(changed.quote));
                  setChanged(null);
                  router.push("/checkout");
                }}
              />
            </View>
            <View style={{ flexDirection: "row" }}>
              <Button label="같은 조건의 다른 숙소 보기" variant="ghost" onPress={() => setChanged(null)} />
            </View>
          </Box>
        </ScrollView>
      </SafeAreaView>
    );
  }

  return (
    <SafeAreaView edges={["top"]} style={{ flex: 1 }}>
      <ScrollView contentContainerStyle={{ paddingBottom: 24 }}>
        <Text style={[f.h1, { paddingHorizontal: 20, paddingTop: 12 }]}>예약</Text>
        <Box>
          <View style={f.chips}>
            {REGIONS.map((r) => (
              <Chip key={r.code} label={r.label} on={region === r.code} onPress={() => setRegion(r.code)} />
            ))}
          </View>
          <Stepper label="체크인" value={kstText(`${checkIn}T00:00:00+09:00`, false)} dec={() => setOffset(Math.max(0, offset - 1))} inc={() => setOffset(offset + 1)} />
          <Stepper label="숙박" value={`${n}박 · ${kstText(`${checkOut}T00:00:00+09:00`, false)} 체크아웃`} dec={() => setN(Math.max(1, n - 1))} inc={() => setN(Math.min(30, n + 1))} />
          <Stepper label="성인" value={`${adults}명`} dec={() => setAdults(Math.max(1, adults - 1))} inc={() => setAdults(Math.min(8, adults + 1))} />
          <View style={{ flexDirection: "row" }}>
            <Button label={`${nights(checkIn, checkOut)}박 숙소 찾기`} onPress={() => setQuery({ region, checkIn, checkOut, adults })} />
          </View>
        </Box>
        {error && <Text style={[f.err, { padding: 20 }]}>{error}</Text>}
        {query && stays.isPending && <Loading />}
        {stays.isError && <ErrorState onRetry={() => stays.refetch()} />}
        {stays.data && stays.data.stays.length === 0 && <ErrorState message="조건에 맞는 숙소가 없어요. 날짜나 지역을 바꿔 보세요." />}
        {stays.data?.stays.map((s) => (
          <Box key={`${s.supplier}:${s.name}`} title={s.name} right={<Text style={f.muted}>{won(s.minAmount)}~</Text>}>
            {s.freeCancelUntil && <Badge label={`${kstText(s.freeCancelUntil)} 전까지 무료 취소`} />}
            {s.offers.map((o) => (
              <View key={o.offerId} style={[f.row, { borderTopWidth: 1, borderTopColor: color.line, paddingTop: 10 }]}>
                <View style={{ flex: 1 }}>
                  <Text style={f.strong}>{o.optionName}</Text>
                  <Text style={f.muted}>
                    {nights(query!.checkIn, query!.checkOut)}박 총액 · 세금·수수료 포함{o.freeCancelUntil ? "" : " · 환불 불가"}
                  </Text>
                </View>
                <Text style={f.price}>{won(o.amount)}</Text>
                <Pressable
                  accessibilityRole="button"
                  disabled={quote.isPending}
                  onPress={() => pick(o)}
                  style={{ paddingHorizontal: 14, height: 40, borderRadius: 12, backgroundColor: color.primary, justifyContent: "center", opacity: quote.isPending ? 0.5 : 1 }}
                >
                  <Text style={{ color: "#fff", fontWeight: "700" }}>선택</Text>
                </Pressable>
              </View>
            ))}
          </Box>
        ))}
      </ScrollView>
    </SafeAreaView>
  );
}

function Stepper({ label, value, dec, inc }: { label: string; value: string; dec: () => void; inc: () => void }) {
  const btn = { width: 40, height: 40, borderRadius: 12, borderWidth: 1, borderColor: color.lineStrong, alignItems: "center", justifyContent: "center" } as const;
  return (
    <View style={f.row}>
      <Text style={[f.muted, { width: 48 }]}>{label}</Text>
      <Text style={[f.strong, { flex: 1 }]}>{value}</Text>
      <Pressable accessibilityRole="button" accessibilityLabel={`${label} 줄이기`} onPress={dec} style={btn}>
        <Text style={f.strong}>−</Text>
      </Pressable>
      <Pressable accessibilityRole="button" accessibilityLabel={`${label} 늘리기`} onPress={inc} style={btn}>
        <Text style={f.strong}>+</Text>
      </Pressable>
    </View>
  );
}
