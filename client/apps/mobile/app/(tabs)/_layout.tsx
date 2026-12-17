import { Tabs } from "expo-router/tabs";
import { View } from "react-native";
import { color, tabs } from "@yeogi/tokens";

// 하단 탭 5개 (D7). 아이콘은 디자인 확정 후 교체
const route: Record<string, string> = { home: "index", booking: "booking", gift: "gift", trips: "trips", my: "my" };

export default function TabLayout() {
  return (
    <Tabs
      screenOptions={{
        headerShown: false,
        tabBarActiveTintColor: color.primary,
        tabBarInactiveTintColor: color.inkMuted,
        tabBarStyle: { backgroundColor: color.surface, borderTopColor: color.line },
        sceneStyle: { backgroundColor: color.ground },
      }}
    >
      {tabs.map((t) => (
        <Tabs.Screen
          key={t.key}
          name={route[t.key]!}
          options={{
            title: t.label,
            tabBarIcon: ({ color: c }) => <View style={{ width: 22, height: 22, borderRadius: 7, backgroundColor: c }} />,
          }}
        />
      ))}
    </Tabs>
  );
}
