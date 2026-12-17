import { Pressable, ScrollView, StyleSheet, Text, View } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { router } from "expo-router";
import { useHome } from "@yeogi/api";
import { color, radius } from "@yeogi/tokens";
import { ProductCard } from "../../src/ProductCard";
import { ErrorState, Loading } from "../../src/ui";

export default function Home() {
  const home = useHome();
  return (
    <SafeAreaView style={{ flex: 1 }} edges={["top"]}>
      <View style={s.top}>
        <Text style={s.logo}>여기선물</Text>
        <Pressable style={s.search} onPress={() => router.push("/products")} accessibilityRole="search">
          <Text style={{ color: color.inkMuted }}>상품·지역 검색</Text>
        </Pressable>
      </View>
      {home.isPending ? (
        <Loading />
      ) : home.isError ? (
        <ErrorState onRetry={() => home.refetch()} />
      ) : (
        <ScrollView contentContainerStyle={{ paddingBottom: 24 }}>
          <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={s.chips}>
            {["숙소", "렌터카"].map((label) => (
              <Pressable key={label} style={s.chip} onPress={() => router.push("/booking")}>
                <Text style={s.chipText}>{label}</Text>
              </Pressable>
            ))}
            {home.data.categories.map((c) => (
              <Pressable
                key={c.code}
                style={s.chip}
                onPress={() => router.push({ pathname: "/products", params: { category: c.code } })}
              >
                <Text style={s.chipText}>{c.name}</Text>
              </Pressable>
            ))}
          </ScrollView>
          {home.data.curations.map((c) => (
            <View key={c.code} style={{ paddingTop: 16 }}>
              <Text style={s.h2}>{c.title}</Text>
              <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={s.rail}>
                {c.items.map((p) => (
                  <ProductCard key={p.id} p={p} />
                ))}
              </ScrollView>
            </View>
          ))}
        </ScrollView>
      )}
    </SafeAreaView>
  );
}

const s = StyleSheet.create({
  top: { flexDirection: "row", alignItems: "center", gap: 12, paddingHorizontal: 20, paddingVertical: 12 },
  logo: { fontSize: 22, fontWeight: "800", color: color.ink },
  search: {
    flex: 1,
    height: 40,
    borderRadius: radius.pill,
    backgroundColor: color.surface,
    borderWidth: 1,
    borderColor: color.line,
    justifyContent: "center",
    paddingHorizontal: 16,
  },
  chips: { gap: 8, paddingHorizontal: 20, paddingVertical: 4 },
  chip: {
    height: 36,
    paddingHorizontal: 14,
    borderRadius: radius.pill,
    backgroundColor: color.surface,
    borderWidth: 1,
    borderColor: color.line,
    justifyContent: "center",
  },
  chipText: { fontSize: 14, fontWeight: "600", color: color.ink },
  h2: { fontSize: 19, fontWeight: "700", color: color.ink, paddingHorizontal: 20, marginBottom: 10 },
  rail: { gap: 12, paddingHorizontal: 20 },
});
