import { useState } from "react";
import { ActivityIndicator, Image, Pressable, StyleSheet, Text, View, type ViewStyle } from "react-native";
import { color, radius } from "@yeogi/tokens";
import { imageUri } from "@yeogi/api";

export function Thumb({ url, style }: { url?: string | null; style?: ViewStyle }) {
  const uri = imageUri(url);
  // 못 읽으면(저장소·CDN 오류) 회색 슬롯
  const [failed, setFailed] = useState<string | null>(null);
  if (uri && failed !== uri)
    return <Image source={{ uri }} style={[styles.thumb, style as object]} onError={() => setFailed(uri)} accessibilityIgnoresInvertColors />;
  return (
    <View style={[styles.thumb, styles.placeholder, style]} accessibilityLabel="사진">
      <Text style={styles.placeholderText}>사진</Text>
    </View>
  );
}

export function Loading() {
  return (
    <View style={styles.state}>
      <ActivityIndicator color={color.primary} />
    </View>
  );
}

export function ErrorState({ message = "잠시 연결이 원활하지 않아요.", onRetry }: { message?: string; onRetry?: () => void }) {
  return (
    <View style={styles.state}>
      <Text style={styles.muted}>{message}</Text>
      {onRetry && <Button label="다시 시도" variant="ghost" onPress={onRetry} />}
    </View>
  );
}

export function Button({
  label,
  onPress,
  variant = "primary",
  disabled,
}: {
  label: string;
  onPress?: () => void;
  variant?: "primary" | "ghost";
  disabled?: boolean;
}) {
  const ghost = variant === "ghost";
  return (
    <Pressable
      accessibilityRole="button"
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => [styles.btn, ghost && styles.btnGhost, (pressed || disabled) && { opacity: 0.6 }]}
    >
      <Text style={[styles.btnText, ghost && { color: color.ink }]}>{label}</Text>
    </Pressable>
  );
}

export const styles = StyleSheet.create({
  thumb: { width: "100%", aspectRatio: 4 / 3 },
  placeholder: { backgroundColor: color.placeholder, alignItems: "center", justifyContent: "center" },
  placeholderText: { color: color.inkMuted, fontSize: 13 },
  state: { padding: 48, alignItems: "center", gap: 12 },
  muted: { color: color.inkMuted },
  btn: {
    flex: 1,
    minHeight: 52,
    borderRadius: radius.button,
    backgroundColor: color.primary,
    alignItems: "center",
    justifyContent: "center",
    paddingHorizontal: 18,
  },
  btnGhost: { backgroundColor: color.surface, borderWidth: 1, borderColor: color.lineStrong },
  btnText: { color: "#fff", fontWeight: "700", fontSize: 16 },
});
