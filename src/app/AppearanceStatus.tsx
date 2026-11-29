import { useSyncExternalStore } from "react";
import { Button } from "../components/Button";
import { appearanceNoticeClass } from "../components/statusStyles";
import { appearanceRuntime } from "../themes/appearanceRuntimeInstance";

export function AppearanceStatus() {
  const { error } = useSyncExternalStore(
    appearanceRuntime.subscribe,
    appearanceRuntime.getStartupSnapshot,
    appearanceRuntime.getStartupSnapshot,
  );
  return (
    <div className={error ? appearanceNoticeClass : undefined} role="status">
      {error && (
        <>
          <p className="mt-0 mb-3">{error}</p>
          <Button onClick={appearanceRuntime.dismissStartupError}>Dismiss theme notice</Button>
        </>
      )}
    </div>
  );
}
