import { handleDocsNavigation } from "./handleDocsNavigation";
import Link from "@docusaurus/Link";
import { useLocation } from "@docusaurus/router";
import { useDocsSidebar, isActiveSidebarItem } from "@docusaurus/plugin-content-docs/client";
import type { PropSidebarItem } from "@docusaurus/plugin-content-docs";

function SidebarItem({
  item,
  pathname,
  onNavigate,
}: {
  item: PropSidebarItem;
  pathname: string;
  onNavigate?: () => void;
}) {
  if (item.type === "html") return null;
  if (item.type === "category")
    return <SidebarGroup item={item} pathname={pathname} onNavigate={onNavigate} />;
  const active = isActiveSidebarItem(item, pathname);
  return (
    <Link
      to={item.href}
      onClick={(event) => {
        if (onNavigate) handleDocsNavigation(event, onNavigate);
      }}
      aria-current={active ? "page" : undefined}
      className={`block min-h-8.75 box-border py-1.75 text-docs-sidebar hover:no-underline focus-visible:outline-2 focus-visible:outline-focus-ring pointer-coarse:min-h-11 ${active ? "font-semibold text-accent hover:text-accent forced-colors:underline" : "text-content-muted hover:text-content-strong"}`}
    >
      {item.label}
    </Link>
  );
}

function SidebarGroup({
  item,
  pathname,
  onNavigate,
}: {
  item: Extract<PropSidebarItem, { type: "category" }>;
  pathname: string;
  onNavigate?: () => void;
}) {
  return (
    <div className="mb-5">
      <div className="mb-1.5 text-sm font-semibold text-content-strong">{item.label}</div>
      <div className="grid">
        {item.items.map((child, index) => (
          <SidebarItem key={index} item={child} pathname={pathname} onNavigate={onNavigate} />
        ))}
      </div>
    </div>
  );
}

export function DocsSidebarContents({ onNavigate }: { onNavigate?: () => void }) {
  const sidebar = useDocsSidebar();
  const { pathname } = useLocation();
  return (
    <nav aria-label="Documentation sidebar">
      {sidebar?.items.map((item, index) => (
        <SidebarItem key={index} item={item} pathname={pathname} onNavigate={onNavigate} />
      ))}
    </nav>
  );
}

export function DocsSidebar() {
  return (
    <aside
      aria-label="Documentation navigation"
      className="docs-sidebar sticky top-docs-header h-[calc(100vh-4.25rem)] box-border overflow-y-auto border-0 border-e border-solid border-border bg-surface-sidebar pt-7 pe-4 pb-9 docs-navigation:hidden"
    >
      <DocsSidebarContents />
    </aside>
  );
}
