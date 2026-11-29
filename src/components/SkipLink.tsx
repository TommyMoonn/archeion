import type { MouseEvent } from "react";

export const MAIN_CONTENT_ID = "archeion-main-content";
export const ABOUT_MAIN_CONTENT_ID = "about-main-content";
export const ARCHIVE_MANAGER_MAIN_CONTENT_ID = "archive-manager-main-content";
export const SETTINGS_MAIN_CONTENT_ID = "settings-main-content";
export const THEME_MANAGER_MAIN_CONTENT_ID = "theme-manager-main-content";

type SkipLinkProps = {
  targetId: string;
};

export function SkipLink({ targetId }: SkipLinkProps) {
  const focusTarget = (event: MouseEvent<HTMLAnchorElement>) => {
    const target = event.currentTarget.ownerDocument.getElementById(targetId);
    if (!(target instanceof HTMLElement)) return;

    event.preventDefault();
    target.focus();
  };

  return (
    <a
      className="fixed z-1300 inset-bs-skip-link-top start-skip-link-start border border-solid border-line rounded-control bg-surface-raised px-skip-link-inline py-skip-link-block font-semibold text-text-strong no-underline shadow-app-popover skip-link-offscreen focus-visible:transform-none"
      data-slot="skip-link"
      href={`#${targetId}`}
      onClick={focusTarget}
    >
      Skip to content
    </a>
  );
}
