import { LoadingStatus } from "./LoadingStatus";

export function CollectionLoading({ message }: { message: string }) {
  return <LoadingStatus message={message} className="collection-content__loading" />;
}
