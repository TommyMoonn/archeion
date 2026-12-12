declare module "*.png" {
  const url: string;
  export default url;
}

declare module "@generated/archeion-docs-search/default/index.json" {
  const index: import("./search/types").DocsSearchData;
  export default index;
}
