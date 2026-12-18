import { Pressable, Text, View } from "react-native";
import type { usePhoneAuth } from "@yeogi/api";
import { Box, f, Field } from "./form";
import { Button } from "./ui";

type Auth = ReturnType<typeof usePhoneAuth>;

/** 가입 없이 휴대폰 번호 인증으로 열기 (내 이용권·주문 조회 공용) */
export function PhoneGate({ auth, title, lead }: { auth: Auth; title: string; lead: string }) {
  return (
    <>
      <View style={f.hero}>
        <Text style={f.h1}>{title}</Text>
        <Text style={f.muted}>{lead}</Text>
      </View>
      <Box>
        <Field
          label="휴대폰 번호 (주문할 때 쓴 번호, 쿠폰을 받은 번호)"
          value={auth.phone}
          keyboardType="phone-pad"
          autoComplete="tel"
          placeholder="010-1234-5678"
          onChangeText={auth.setPhone}
        />
        <View style={{ flexDirection: "row" }}>
          <Button
            variant="ghost"
            label={auth.resendIn > 0 ? `재전송 ${auth.resendIn}초` : auth.codeSent ? "재전송" : "인증번호 받기"}
            disabled={!auth.phoneOk || auth.sending || auth.resendIn > 0}
            onPress={auth.sendCode}
          />
        </View>
        {auth.codeSent && (
          <>
            <Field
              label="인증번호 6자리"
              value={auth.code}
              keyboardType="number-pad"
              autoComplete="sms-otp"
              textContentType="oneTimeCode"
              maxLength={6}
              onChangeText={auth.setCode}
            />
            <View style={{ flexDirection: "row" }}>
              <Button label="확인" disabled={auth.code.length !== 6 || auth.verifying} onPress={auth.verify} />
            </View>
          </>
        )}
        {auth.error && (
          <Text style={f.err} accessibilityRole="alert">
            {auth.error}
          </Text>
        )}
      </Box>
    </>
  );
}

export function SignedAs({ auth }: { auth: Auth }) {
  const p = auth.guest?.phone ?? "";
  return (
    <View style={[f.row, { paddingHorizontal: 20, paddingTop: 8 }]}>
      <Text style={f.muted}>
        {p.slice(0, 3)}-****-{p.slice(-4)} 번호로 보고 있어요
      </Text>
      <Pressable onPress={auth.signOut} accessibilityRole="button">
        <Text style={f.link}>다른 번호로 보기</Text>
      </Pressable>
    </View>
  );
}
