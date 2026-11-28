import { cn } from "@/utils/cn";
import { Spinner } from "./ui/spinner";

export function LoadingStatus({
  message,
  className,
  showMessage = false,
}: {
  message: string;
  className?: string;
  showMessage?: boolean;
}) {
  return showMessage ? (
    <div
      className={cn("relative grid place-items-center text-center text-body text-muted", className)}
      role="status"
    >
      <Spinner aria-hidden="true" role="presentation" className="size-6 stroke-2" data-visible />
      <span className="absolute top-full mt-3 whitespace-nowrap">{message}</span>
    </div>
  ) : (
    <Spinner
      aria-label={message}
      className={cn("size-6 stroke-2 text-muted", className)}
      data-visible
    />
  );
}
