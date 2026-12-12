export function ProductPreview() {
  return (
    <section
      data-enter=""
      aria-label="Archeion application preview"
      className="pb-16 landing-mobile:pb-11"
    >
      <div
        data-tilt=""
        className="mx-auto w-landing-content landing-tablet:w-landing-media-tablet landing-mobile:w-landing-media-mobile"
      >
        <img
          src="/archeion/assets/images/landing-library.webp"
          alt="Archeion Library showing an EPUB collection, folders, search, filters, and book covers."
          width={1480}
          height={906}
          fetchPriority="high"
          loading="eager"
          decoding="async"
          className="block h-auto w-full rounded-xl border border-solid border-landing-preview-border shadow-landing-preview landing-mobile:rounded-card"
        />
      </div>
    </section>
  );
}
