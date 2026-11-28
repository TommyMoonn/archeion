import { Button } from "./Button";
import { Alert } from "./ui/alert";
import { Spinner } from "./ui/spinner";
import {
  useUtilityWindowLoadState,
  type UtilityWindowLoadState,
} from "./useUtilityWindowLoadState";

export function UtilityWindowLoadStatus({
  title,
  state,
  errorMessageClassName,
}: {
  title: string;
  state: UtilityWindowLoadState;
  errorMessageClassName?: string;
}) {
  if (state === "error") {
    return (
      <div
        className="grid min-w-0 max-w-readable-copy content-start justify-items-start gap-utility-recovery text-body text-error-strong wrap-anywhere"
        data-utility-stage="error"
      >
        <Alert className={errorMessageClassName}>
          {title} could not be loaded. Reload this window to try again.
        </Alert>
        <Button onClick={() => location.reload()} variant="secondary">
          Reload window
        </Button>
      </div>
    );
  }

  return (
    <div className="grid size-full place-items-center text-muted" data-utility-stage="loading">
      <Spinner aria-label={`Loading ${title}`} className="size-6 stroke-2" data-visible />
    </div>
  );
}

export function UtilityWindowLoading({ title }: { title: string }) {
  const state = useUtilityWindowLoadState();
  return <UtilityWindowLoadStatus state={state} title={title} />;
}
