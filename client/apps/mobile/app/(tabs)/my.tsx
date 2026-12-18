import { Pressable, Text, View } from "react-native";
import { router } from "expo-router";
import { SafeAreaView } from "react-native-safe-area-context";
import { Box, f } from "../../src/form";
import { store } from "../../src/store";

/** 마이 — 1단계는 가입 없이 쓰므로 번호 기준 메뉴만. 회원(카카오 로그인)은 다음 구간 */
export default function My() {
  const g = store.guest();
  const Item = ({ title, sub, to }: { title: string; sub: string; to: "/orders" | "/trips" }) => (
    <Pressable accessibilityRole="link" onPress={() => router.push(to)} style={f.item}>
      <Text style={f.strong}>{title}</Text>
      <Text style={f.muted}>{sub}</Text>
    </Pressable>
  );
  return (
    <SafeAreaView edges={["top"]} style={{ flex: 1 }}>
      <Text style={[f.h1, { paddingHorizontal: 20, paddingTop: 12 }]}>마이</Text>
      {g && (
        <Text style={[f.muted, { paddingHorizontal: 20, paddingTop: 8 }]}>
          {g.phone.slice(0, 3)}-****-{g.phone.slice(-4)} 번호로 인증돼 있어요
        </Text>
      )}
      <Box>
        <Item title="주문 조회" sub="휴대폰 번호로 주문 내역·취소" to="/orders" />
        <View style={{ marginTop: 4 }}>
          <Item title="내 이용권" sub="받은 쿠폰과 예약" to="/trips" />
        </View>
      </Box>
      <View style={f.note}>
        <Text style={f.muted}>가입하지 않아도 모든 기능을 쓸 수 있어요. 문의는 고객센터(평일 10~18시)로 연락 주세요.</Text>
      </View>
    </SafeAreaView>
  );
}
