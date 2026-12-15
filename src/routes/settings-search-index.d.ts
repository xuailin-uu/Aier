declare module "virtual:settings-search-index" {
  const index: Record<string, readonly [text: string, target: string][]>;
  export default index;
}
