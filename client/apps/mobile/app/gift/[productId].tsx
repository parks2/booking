import { useState } from "react";
import { ScrollView, Text, View } from "react-native";
import { Stack, router, useLocalSearchParams } from "expo-router";
import { formatPhone, MAX_MESSAGE, MAX_RECIPIENTS, MESSAGE_CARDS, parsePhones, useProduct, won } from "@yeogi/api";
import { Box, Chip, f, Field, Footer } from "../../src/form";
import { store } from "../../src/store";
import { Button, ErrorState, Loading } from "../../src/ui";

/** 선물하기 1/2 — 받는 사람·메시지 카드 (Recipients 목업) */
export default function GiftRecipients() {
  const { productId = "" } = useLocalSearchParams<{ productId: string }>();
  const product = useProduct(productId);
  const prev = store.draft();
  const resume = prev?.purpose === "gift" && prev.coupon?.productId === productId ? prev : null;

  const [phones, setPhones] = useState<string[]>(resume?.recipients ?? []);
  const [input, setInput] = useState("");
  const [bad, setBad] = useState<string[]>([]);
  const [card, setCard] = useState<string>(resume?.messageCard?.templateCode ?? MESSAGE_CARDS[0].code);
  const [sender, setSender] = useState(resume?.messageCard?.senderName ?? store.buyer()?.name ?? "");
  const [message, setMessage] = useState(resume?.messageCard?.message ?? MESSAGE_CARDS[0].text);
  const recent = store.recentRecipients().filter((p) => !phones.includes(p));

  if (product.isPending) return <Loading />;
  if (product.isError) return <ErrorState onRetry={() => product.refetch()} />;
  const p = product.data;

  const add = (text: string) => {
    const { valid, invalid } = parsePhones(text);
    setPhones([...phones, ...valid.filter((v) => !phones.includes(v))].slice(0, MAX_RECIPIENTS));
    setBad(invalid);
    setInput(invalid.join(" "));
  };
  // 여러 번호를 붙여 넣으면(줄바꿈·쉼표가 들어오면) 바로 나눈다
  const onChange = (t: string) => (/[\n,;]/.test(t) ? add(t) : setInput(t));
  const pickCard = (code: string) => {
    const next = MESSAGE_CARDS.find((c) => c.code === code)!;
    if (!message.trim() || MESSAGE_CARDS.some((c) => c.text === message)) setMessage(next.text);
    setCard(code);
  };
  const over = phones.length >= MAX_RECIPIENTS;
  const canNext = phones.length > 0 && sender.trim().length > 0 && sender.length <= 20 && message.length <= MAX_MESSAGE;

  const next = () => {
    store.saveDraft({
      purpose: "gift",
      coupon: { productId: p.id, name: p.name, brand: p.brand, unitPrice: p.salePrice, validDays: p.validDays, quantity: 1 },
      bookings: [],
      recipients: phones,
      messageCard: { templateCode: card, senderName: sender.trim(), message: message.trim() },
    });
    router.push("/checkout");
  };

  return (
    <View style={{ flex: 1 }}>
      <Stack.Screen options={{ title: "선물하기 · 1 / 2 단계" }} />
      <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={{ paddingBottom: 24 }}>
        <View style={f.hero}>
          <Text style={f.h1}>누구에게 보낼까요?</Text>
          <Text style={f.muted}>받는 분은 가입 없이 문자 링크로 바로 써요 · 최대 {MAX_RECIPIENTS}명</Text>
        </View>
        <Box>
          <Field
            label="휴대폰 번호 — 여러 개를 한 번에 붙여 넣어도 돼요"
            placeholder="010-1234-5678"
            keyboardType="phone-pad"
            value={input}
            editable={!over}
            onChangeText={onChange}
            onSubmitEditing={() => add(input)}
            returnKeyType="done"
          />
          <Button label="추가" variant="ghost" disabled={!input.trim() || over} onPress={() => add(input)} />
          {bad.length > 0 && <Text style={f.err}>번호가 짧거나 형식이 달라요. 확인해 주세요: {bad.join(", ")}</Text>}
          {over && <Text style={f.err}>받는 분은 {MAX_RECIPIENTS}명까지예요</Text>}
          {phones.length > 0 && (
            <View style={f.chips}>
              {phones.map((ph) => (
                <Chip key={ph} on label={formatPhone(ph)} onRemove={() => setPhones(phones.filter((x) => x !== ph))} />
              ))}
            </View>
          )}
          {recent.length > 0 && (
            <>
              <Text style={f.muted}>최근 보낸 사람</Text>
              <View style={f.chips}>
                {recent.slice(0, 5).map((ph) => (
                  <Chip key={ph} label={`+ ${formatPhone(ph)}`} onPress={() => !over && setPhones([...phones, ph])} />
                ))}
              </View>
            </>
          )}
        </Box>
        <Box title="메시지 카드">
          <View style={f.chips}>
            {MESSAGE_CARDS.map((c) => (
              <Chip key={c.code} label={c.label} on={card === c.code} onPress={() => pickCard(c.code)} />
            ))}
          </View>
          <Field label="보내는 사람" value={sender} maxLength={20} placeholder="받는 분이 알아볼 이름" onChangeText={setSender} />
          <Field label={`메시지 (${message.length}/${MAX_MESSAGE}자)`} value={message} maxLength={MAX_MESSAGE} multiline onChangeText={setMessage} />
        </Box>
      </ScrollView>
      <Footer>
        <View style={f.row}>
          <Text style={f.muted}>
            {phones.length}명 × {won(p.salePrice)}
          </Text>
          <Text style={f.price}>{won(p.salePrice * phones.length)}</Text>
        </View>
        <View style={{ flexDirection: "row" }}>
          <Button label="다음" disabled={!canNext} onPress={next} />
        </View>
      </Footer>
    </View>
  );
}
