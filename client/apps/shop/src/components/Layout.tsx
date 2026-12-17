import { NavLink, Outlet } from "react-router-dom";
import { tabs } from "@yeogi/tokens";

const path: Record<string, string> = { home: "/", booking: "/booking", gift: "/gift", trips: "/trips", my: "/my" };

export function Layout() {
  return (
    <div className="screen">
      <main className="content">
        <Outlet />
      </main>
      <nav className="tabbar" aria-label="주 메뉴">
        {tabs.map((t) => (
          <NavLink key={t.key} to={path[t.key]!} end={t.key === "home"} className={({ isActive }) => (isActive ? "tab on" : "tab")}>
            <span className="tab-dot" aria-hidden />
            {t.label}
          </NavLink>
        ))}
      </nav>
    </div>
  );
}
