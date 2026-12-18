// 주문서·결제 화면용 작은 부품 (웹 styles.css의 .box·.field·.chip·.check와 같은 모양)
import type { ReactNode } from "react";
import { Pressable, StyleSheet, Text, TextInput, View, type TextInputProps } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { color, radius } from "@yeogi/tokens";

export function Box({ title, right, children }: { title?: string; right?: ReactNode; children: ReactNode }) {
  return (
    <View style={f.box}>
      {(title || right) && (
        <View style={f.row}>
          {title ? <Text style={f.h2}>{title}</Text> : <View />}
          {right}
        </View>
      )}
      {children}
    </View>
  );
}

export function Field({ label, ...props }: { label: string } & TextInputProps) {
  return (
    <View style={{ gap: 6 }}>
      <Text style={f.label}>{label}</Text>
      <TextInput accessibilityLabel={label} placeholderTextColor={color.inkMuted} style={[f.input, props.multiline && f.area]} {...props} />
    </View>
  );
}

export function Chip({ label, on, onPress, onRemove }: { label: string; on?: boolean; onPress?: () => void; onRemove?: () => void }) {
  return (
    <Pressable accessibilityRole="button" accessibilityState={{ selected: on }} onPress={onPress} style={[f.chip, on && f.chipOn]}>
      <Text style={[f.chipText, on && { color: color.primaryInk }]}>{label}</Text>
      {onRemove && (
        <Pressable accessibilityLabel={`${label} 빼기`} onPress={onRemove} hitSlop={10}>
          <Text style={{ color: color.inkMuted, fontSize: 16 }}> ×</Text>
        </Pressable>
      )}
    </Pressable>
  );
}

export function Check({ label, checked, onPress, strong }: { label: string; checked: boolean; onPress: () => void; strong?: boolean }) {
  return (
    <Pressable accessibilityRole="checkbox" accessibilityState={{ checked }} onPress={onPress} style={f.check}>
      <View style={[f.box20, checked && f.box20On]}>{checked && <Text style={f.tick}>✓</Text>}</View>
      <Text style={[{ flex: 1, color: color.ink, fontSize: 14 }, strong && { fontWeight: "700", fontSize: 15 }]}>{label}</Text>
    </Pressable>
  );
}

export function Badge({ label, tone = "done" }: { label: string; tone?: "done" | "warn" | "fail" | "info" }) {
  const t = {
    done: [color.primarySoft, color.primaryInk],
    warn: [color.urgentSoft, color.urgentInk],
    fail: [color.dangerSoft, color.danger],
    info: [color.infoSoft, color.infoInk],
  }[tone];
  return <Text style={[f.badge, { backgroundColor: t[0], color: t[1] }]}>{label}</Text>;
}

export function Footer({ children }: { children: ReactNode }) {
  return (
    <SafeAreaView edges={["bottom"]} style={f.footer}>
      {children}
    </SafeAreaView>
  );
}

export function Sum({ label, value, total }: { label: string; value: string; total?: boolean }) {
  return (
    <View style={[f.row, total && f.total]}>
      <Text style={[f.sum, total && f.sumTotal]}>{label}</Text>
      <Text style={[f.sum, total && f.sumTotal]}>{value}</Text>
    </View>
  );
}

export const f = StyleSheet.create({
  box: { marginHorizontal: 16, marginTop: 12, padding: 16, gap: 10, backgroundColor: color.surface, borderRadius: radius.card, borderWidth: 1, borderColor: color.line },
  row: { flexDirection: "row", justifyContent: "space-between", alignItems: "center", gap: 8 },
  h2: { fontSize: 16, fontWeight: "700", color: color.ink },
  h1: { fontSize: 22, fontWeight: "700", color: color.ink, lineHeight: 30 },
  hero: { paddingHorizontal: 20, paddingTop: 24, paddingBottom: 4, gap: 6 },
  label: { fontSize: 13, fontWeight: "600", color: color.inkMuted },
  input: { minHeight: 48, borderRadius: radius.input, borderWidth: 1, borderColor: color.lineStrong, paddingHorizontal: 14, fontSize: 16, color: color.ink, backgroundColor: color.surface },
  area: { minHeight: 88, paddingTop: 12, textAlignVertical: "top" },
  chip: { flexDirection: "row", alignItems: "center", height: 36, paddingHorizontal: 14, borderRadius: radius.pill, backgroundColor: color.surface, borderWidth: 1, borderColor: color.line },
  chipOn: { backgroundColor: color.primarySoft, borderColor: color.primary },
  chipText: { fontSize: 14, fontWeight: "600", color: color.ink },
  chips: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
  check: { flexDirection: "row", gap: 10, alignItems: "center", minHeight: 32 },
  box20: { width: 22, height: 22, borderRadius: 6, borderWidth: 2, borderColor: color.lineStrong, alignItems: "center", justifyContent: "center" },
  box20On: { backgroundColor: color.primary, borderColor: color.primary },
  tick: { color: "#fff", fontWeight: "800", fontSize: 13 },
  badge: { alignSelf: "flex-start", fontSize: 12, fontWeight: "600", borderRadius: radius.chip, paddingHorizontal: 8, paddingVertical: 2, overflow: "hidden" },
  footer: { paddingHorizontal: 16, paddingTop: 12, gap: 6, backgroundColor: color.surface, borderTopWidth: 1, borderTopColor: color.line },
  sum: { fontSize: 14, color: color.ink },
  total: { paddingTop: 8, borderTopWidth: 1, borderTopColor: color.line },
  sumTotal: { fontSize: 17, fontWeight: "800" },
  muted: { color: color.inkMuted, fontSize: 13 },
  ok: { color: color.primaryInk, fontSize: 13, fontWeight: "600" },
  err: { color: color.danger, fontSize: 13 },
  strong: { fontSize: 15, fontWeight: "700", color: color.ink },
  price: { fontSize: 16, fontWeight: "800", color: color.ink },
  link: { color: color.primaryInk, fontWeight: "600", fontSize: 14, textDecorationLine: "underline" },
  note: { marginHorizontal: 16, marginTop: 12, padding: 14, borderRadius: radius.card, backgroundColor: color.surfaceMuted },
  item: { gap: 2, paddingBottom: 10, borderBottomWidth: 1, borderBottomColor: color.line },
});
