import type { ComponentProps } from "react";
import { Link as LinkIcon } from "lucide-react";
import useBrokenLinks from "@docusaurus/useBrokenLinks";

export function DocsHeading({ children, ...props }: ComponentProps<"h2">) {
  useBrokenLinks().collectAnchor(props.id);
  return (
    <h2
      {...props}
      tabIndex={-1}
      className="group mt-9 mb-3 scroll-mt-24 font-docs text-docs-heading font-normal tracking-display text-balance text-content-strong first:mt-0 focus-visible:outline-2 focus-visible:outline-focus-ring docs-narrow:text-docs-heading-mobile"
    >
      {children}
      {props.id && (
        <a
          data-copy-exclude
          href={`#${props.id}`}
          aria-label={`Link to ${typeof children === "string" ? children : props.id.replaceAll("-", " ")}`}
          className="ms-2 inline-flex size-6 items-center justify-center align-middle text-content-subtle opacity-0 group-hover:opacity-100 focus:opacity-100 focus-visible:outline-2 focus-visible:outline-focus-ring pointer-coarse:opacity-100"
        >
          <LinkIcon aria-hidden="true" className="size-3.5" />
        </a>
      )}
    </h2>
  );
}
