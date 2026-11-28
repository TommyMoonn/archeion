import { LoadingStatus } from "../../components/LoadingStatus";

export function ReaderOpeningStatus() {
  return (
    <div className="reader-loading">
      <LoadingStatus message="Opening book" className="text-current" />
    </div>
  );
}
