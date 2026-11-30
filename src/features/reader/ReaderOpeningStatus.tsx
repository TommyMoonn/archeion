import { LoadingStatus } from "../../components/LoadingStatus";

export function ReaderOpeningStatus() {
  return (
    <div className="absolute inset-0 z-3 grid place-items-center bg-reader-bg text-reader-muted">
      <LoadingStatus
        message="Opening book"
        className="text-current in-[.reader-page]:fixed in-[.reader-page]:inset-0 in-[.reader-page]:m-auto"
      />
    </div>
  );
}
