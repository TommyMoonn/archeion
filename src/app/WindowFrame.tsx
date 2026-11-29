import type { CSSProperties, ReactNode } from "react";

import { SkipLink } from "../components/SkipLink";
import type { AppWindowMode } from "./windowMode";

export function WindowFrame({
  children,
  mode,
  skipTarget,
  style,
  titlebar,
}: {
  children: ReactNode;
  mode: AppWindowMode | "startup";
  skipTarget?: string;
  style?: CSSProperties;
  titlebar?: ReactNode;
}) {
  const contentSurface =
    mode === "main" || mode === "archive-manager" ? "bg-surface-app-frame" : "bg-surface-main";

  return (
    <div
      className="window-app flex h-dvh min-h-0 flex-col overflow-hidden bg-surface-app-frame data-[window-frame=main]:main-titlebar-height has-[[data-startup-loading]]:[&>.window-titlebar]:invisible"
      data-window-frame={mode}
      style={style}
    >
      {skipTarget ? <SkipLink targetId={skipTarget} /> : null}
      {titlebar}
      <div
        className={`window-app__content min-h-0 flex-1 overflow-hidden ${contentSurface}`}
        data-window-frame-content
      >
        {children}
      </div>
    </div>
  );
}
