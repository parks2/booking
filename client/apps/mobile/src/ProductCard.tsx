import { Pressable, StyleSheet, Text, View } from "react-native";
import { router } from "expo-router";
import { color, radius } from "@yeogi/tokens";
import { kindLabel, won, type ProductCard as Card } from "@yeogi/api";
import { Thumb } from "./ui";

export function ProductCard({ p, wide }: { p: Card; wide?: boolean }) {
  return (
    <Pressable
      accessibilityRole="link"
      onPress={() => router.push(`/products/${p.id}`)}
      style={[s.card, wide && s.wide]}
    >
      <Thumb url={p.imageUrl} style={wide ? s.wideThumb : undefined} />
      <View style={[s.body, wide && { padding: 0, flex: 1 }]}>
        <Text style={s.badge}>
          쿠폰 · {kindLabel(p.kind)}
          {p.regionName ? ` · ${p.regionName}` : ""}
        </Text>
        <Text style={s.title} numberOfLines={2}>
          {p.name}
        </Text>
        <Text style={s.brand}>{p.brand}</Text>
        <Text style={s.price}>
          {p.discountPercent > 0 && <Text style={s.discount}>{p.discountPercent}% </Text>}
          {won(p.salePrice)}
        </Text>
      </View>
    </Pressable>
  );
}

const s = StyleSheet.create({
  card: {
    width: 168,
    backgroundColor: color.surface,
    borderRadius: radius.card,
    borderWidth: 1,
    borderColor: color.line,
    overflow: "hidden",
  },
  wide: { width: "100%", flexDirection: "row", gap: 12, padding: 10 },
  wideThumb: { width: 96, height: 96, borderRadius: 12, aspectRatio: undefined },
  body: { padding: 12, gap: 2 },
  badge: {
    alignSelf: "flex-start",
    fontSize: 12,
    fontWeight: "600",
    color: color.primaryInk,
    backgroundColor: color.primarySoft,
    borderRadius: radius.chip,
    paddingHorizontal: 8,
    paddingVertical: 2,
    overflow: "hidden",
  },
  title: { fontSize: 15, fontWeight: "700", color: color.ink },
  brand: { fontSize: 13, color: color.inkMuted },
  price: { fontSize: 16, fontWeight: "800", color: color.ink },
  discount: { color: color.urgent },
});
