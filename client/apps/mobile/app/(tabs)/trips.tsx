import { useState } from "react";
import { Linking, Pressable, ScrollView, Text, View } from "react-native";
import { router } from "expo-router";
import { SafeAreaView } from "react-native-safe-area-context";
import {
  bookingStatusLabel,
  couponStatusLabel,
  periodText,
  splitTrips,
  useMyTrips,
  usePhoneAuth,
  validText,
  won,
  type TripBooking,
  type TripCoupon,
} from "@yeogi/api";
import { SHOP_URL } from "../../src/config";
import { Badge, Box, Chip, f } from "../../src/form";
import { PhoneGate, SignedAs } from "../../src/PhoneGate";
import { store } from "../../src/store";
import { Button, ErrorState, Loading } from "../../src/ui";

const tone = (s: string) =>
  ["confirmed", "active", "completed"].includes(s) ? "done" : ["failed", "cancelled", "cancelled_by_supplier", "refunded", "expired"].includes(s) ? "fail" : "warn";

/** 내 이용권 탭 — 받은 쿠폰과 예약 (가입 없이 번호 인증) */
export default function Trips() {
  const auth = usePhoneAuth(store);
  const trips = useMyTrips(auth.guest?.token);
  const [tab, setTab] = useState<"upcoming" | "past">("upcoming");

  let body;
  if (!auth.guest) {
    body = <PhoneGate auth={auth} title="휴대폰 번호로 내 이용권 보기" lead="가입하지 않아도 돼요. 받은 쿠폰과 예약을 한곳에서 볼 수 있어요." />;
  } else if (trips.isPending) {
    body = <Loading />;
  } else if (trips.isError) {
    body =
      (trips.error as { status?: number }).status === 401 ? (
        <ErrorState message="인증 시간이 지났어요." onRetry={auth.signOut} />
      ) : (
        <ErrorState onRetry={() => trips.refetch()} />
      );
  } else {
    const s = splitTrips(trips.data);
    const view = s[tab];
    body = (
      <>
        <SignedAs auth={auth} />
        <View style={[f.chips, { paddingHorizontal: 20, paddingTop: 8 }]}>
          <Chip label={`사용 가능 ${s.upcoming.bookings.length + s.upcoming.coupons.length}`} on={tab === "upcoming"} onPress={() => setTab("upcoming")} />
          <Chip label={`지난 내역 ${s.past.bookings.length + s.past.coupons.length}`} on={tab === "past"} onPress={() => setTab("past")} />
        </View>
        {view.bookings.length + view.coupons.length === 0 && (
          <ErrorState message={tab === "upcoming" ? "지금 쓸 수 있는 이용권이 없어요." : "지난 내역이 없어요."} />
        )}
        {view.bookings.length > 0 && (
          <Box title="예약">
            {view.bookings.map((b) => (
              <BookingRow key={b.bookingNo} b={b} />
            ))}
          </Box>
        )}
        {view.coupons.length > 0 && (
          <Box title="쿠폰">
            {view.coupons.map((c) => (
              <CouponRow key={c.couponId} c={c} />
            ))}
          </Box>
        )}
      </>
    );
  }

  return (
    <SafeAreaView edges={["top"]} style={{ flex: 1 }}>
      <ScrollView contentContainerStyle={{ paddingBottom: 24 }} keyboardShouldPersistTaps="handled">
        <View style={[f.row, { paddingHorizontal: 20, paddingTop: 12 }]}>
          <Text style={f.h1}>내 이용권</Text>
          <Pressable onPress={() => router.push("/orders")} accessibilityRole="link">
            <Text style={f.link}>주문 조회</Text>
          </Pressable>
        </View>
        {body}
      </ScrollView>
    </SafeAreaView>
  );
}

function BookingRow({ b }: { b: TripBooking }) {
  return (
    <Pressable accessibilityRole="link" onPress={() => router.push(`/bookings/${b.bookingNo}`)} style={f.item}>
      <View style={f.row}>
        <Badge label={b.kind === "car" ? "렌터카" : "숙소"} />
        <Badge label={bookingStatusLabel(b.status)} tone={tone(b.status)} />
      </View>
      <Text style={f.strong}>
        {b.itemName} · {b.optionName}
      </Text>
      <Text style={f.muted}>{periodText(b.startAt, b.endAt)}</Text>
      <View style={f.row}>
        <Text style={f.muted}>예약번호 {b.bookingNo}</Text>
        <Text style={f.price}>{won(b.amount)}</Text>
      </View>
    </Pressable>
  );
}

function CouponRow({ c }: { c: TripCoupon }) {
  return (
    <View style={f.item}>
      <Badge label={couponStatusLabel(c.status)} tone={tone(c.status)} />
      <Text style={f.muted}>{c.brand}</Text>
      <Text style={f.strong}>{c.productName}</Text>
      <Text style={f.muted}>{validText(c.validUntil)}</Text>
      {c.senderName && <Text style={f.muted}>{c.senderName}님이 보낸 선물</Text>}
      {c.linkToken && (
        <View style={{ flexDirection: "row", marginTop: 6 }}>
          {/* 받는 분 쿠폰 페이지는 웹 전용 (같은 링크를 문자로도 받는다) */}
          <Button label="쿠폰 열기" variant="ghost" onPress={() => Linking.openURL(`${SHOP_URL}/g/${c.linkToken}`)} />
        </View>
      )}
    </View>
  );
}
