/** Wrangler Text module rule for `**/*.sh` (see wrangler.jsonc). */
declare module "*.sh" {
  const content: string;
  export default content;
}
