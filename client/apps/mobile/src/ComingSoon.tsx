import { StyleSheet, Text } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { color } from "@yeogi/tokens";

export function ComingSoon({ title, sprint }: { title: string; sprint: string }) {
  return (
    <SafeAreaView style={{ flex: 1 }} edges={["top"]}>
      <Text style={s.title}>{title}</Text>
      <Text style={s.body}>이 화면은 {sprint}에서 만들어요.</Text>
    </SafeAreaView>
  );
}

const s = StyleSheet.create({
  title: { fontSize: 22, fontWeight: "800", color: color.ink, paddingHorizontal: 20, paddingVertical: 12 },
  body: { color: color.inkMuted, textAlign: "center", paddingTop: 48 },
});
