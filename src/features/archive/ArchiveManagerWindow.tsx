import { Component } from "react";
import { useUtilityWindowLoadState } from "../../components/useUtilityWindowLoadState";
import { ArchiveManagerWindowLoading } from "./ArchiveManagerWindowLoading";
import type { ErrorInfo, ReactNode } from "react";

import { initializeArchiveManagerStartup } from "../../app/startupController";
import { ArchiveManagerWindowContent } from "./ArchiveManagerWindowContent";
import { completeArchiveManagerAction } from "./archiveManagerCompletion";
import { useArchive } from "./useArchive";
import {
  ArchiveManagerLayout,
  archiveFallbackClassName,
  archiveFallbackHeadingClassName,
  archiveFallbackMessageClassName,
} from "./ArchiveManagerLayout";

type ArchiveManagerErrorBoundaryProps = {
  children: ReactNode;
};

type ArchiveManagerErrorBoundaryState = {
  error: string | null;
};

const ARCHIVE_MANAGER_OPEN_ERROR =
  "Archive Manager could not open. Close this window and open Archive Manager again.";

export function ArchiveManagerFallback({ message }: { message: string }) {
  return (
    <ArchiveManagerLayout titleId="archive-manager-fallback-title">
      <div className={archiveFallbackClassName} data-tone="error" role="alert">
        <h1 className={archiveFallbackHeadingClassName} id="archive-manager-fallback-title">
          Archive Manager
        </h1>
        <p className={`${archiveFallbackMessageClassName} text-error`}>{message}</p>
      </div>
    </ArchiveManagerLayout>
  );
}

class ArchiveManagerErrorBoundary extends Component<
  ArchiveManagerErrorBoundaryProps,
  ArchiveManagerErrorBoundaryState
> {
  state: ArchiveManagerErrorBoundaryState = { error: null };

  static getDerivedStateFromError(): ArchiveManagerErrorBoundaryState {
    return { error: ARCHIVE_MANAGER_OPEN_ERROR };
  }

  componentDidCatch(error: unknown, errorInfo: ErrorInfo) {
    if (import.meta.env.DEV) {
      console.error("Archive Manager render failed", error, errorInfo);
    }
  }

  render() {
    if (this.state.error) {
      return <ArchiveManagerFallback message={this.state.error} />;
    }

    return this.props.children;
  }
}

const initializeWindow = () => initializeArchiveManagerStartup();

export function ArchiveManagerWindow() {
  const archive = useArchive();
  const initialization = useUtilityWindowLoadState(initializeWindow);

  if (initialization !== "ready") {
    return <ArchiveManagerWindowLoading failed={initialization === "error"} />;
  }

  return (
    <ArchiveManagerErrorBoundary>
      <ArchiveManagerWindowContent
        onArchiveChoiceComplete={completeArchiveManagerAction}
        state={archive}
      />
    </ArchiveManagerErrorBoundary>
  );
}
