import { useState } from "react";
import { FlatList, StyleSheet, TextInput, View } from "react-native";
import { useLocalSearchParams } from "expo-router";
import { useProducts } from "@yeogi/api";
import { color, radius } from "@yeogi/tokens";
import { ProductCard } from "../../src/ProductCard";
import { Button, ErrorState, Loading } from "../../src/ui";

export default function ProductList() {
  const { category } = useLocalSearchParams<{ category?: string }>();
  const [text, setText] = useState("");
  const [q, setQ] = useState<string | undefined>();
  const list = useProducts({ category, q });
  const items = list.data?.pages.flatMap((p) => p.items) ?? [];

  return (
    <View style={{ flex: 1 }}>
      <View style={s.searchRow}>
        <TextInput
          style={s.input}
          value={text}
          onChangeText={setText}
          placeholder="상품·브랜드 검색"
          returnKeyType="search"
          onSubmitEditing={() => setQ(text.trim() || undefined)}
          accessibilityLabel="검색어"
        />
      </View>
      {list.isPending ? (
        <Loading />
      ) : list.isError ? (
        <ErrorState onRetry={() => list.refetch()} />
      ) : (
        <FlatList
          data={items}
          keyExtractor={(p) => p.id}
          contentContainerStyle={{ gap: 10, padding: 20 }}
          renderItem={({ item }) => <ProductCard p={item} wide />}
          onEndReached={() => list.hasNextPage && !list.isFetchingNextPage && list.fetchNextPage()}
          ListEmptyComponent={<ErrorState message="찾는 상품이 없어요. 다른 말로 검색해 보세요." />}
          ListFooterComponent={
            list.hasNextPage ? <Button label="더 보기" variant="ghost" onPress={() => list.fetchNextPage()} /> : undefined
          }
        />
      )}
    </View>
  );
}

const s = StyleSheet.create({
  searchRow: { paddingHorizontal: 20, paddingTop: 8 },
  input: {
    height: 44,
    borderRadius: radius.input,
    borderWidth: 1,
    borderColor: color.lineStrong,
    backgroundColor: color.surface,
    paddingHorizontal: 14,
    fontSize: 16,
  },
});
