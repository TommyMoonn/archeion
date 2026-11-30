import type { ComponentProps } from "react";
import { cn } from "@/utils/cn";

export function StatusPage({
  as: Element = "main",
  className,
  palette = "app",
  ...props
}: ComponentProps<"main"> & { as?: "main" | "section"; palette?: "app" | "reader" }) {
  return (
    <Element
      className={cn(
        "flex flex-col items-center justify-center p-status-inset text-center [&>h1]:mt-status-heading-gap [&>h1]:mb-0 [&>h1]:font-app-display [&>h1]:text-display-medium [&>p:not([data-status-code])]:mt-empty-text [&>p:not([data-status-code])]:mb-0 [&>p:not([data-status-code])]:max-w-status-copy [&>p:not([data-status-code])]:text-body-large [&>p:not([data-status-code])]:wrap-anywhere",
        palette === "reader"
          ? "bg-reader-bg text-reader-muted"
          : "bg-canvas-deep text-muted [&>h1]:text-text-strong [&>p:not([data-status-code])]:text-muted",
        Element === "section" ? "min-h-0" : "min-h-dvh",
        className ?? "status-page",
      )}
      {...props}
    />
  );
}
