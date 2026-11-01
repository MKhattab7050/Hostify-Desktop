// Lets Node's test runner import app modules that use bundler-style extensionless paths ("./lib/api").
import { register } from "node:module";

register("data:text/javascript," + encodeURIComponent(`
export async function resolve(spec, ctx, next) {
  try { return await next(spec, ctx); }
  catch (e) {
    if (!(spec.startsWith(".") || spec.startsWith("/")) || /\\.[cm]?[jt]sx?$/.test(spec)) throw e;
    for (const ext of [".ts", ".tsx"]) { try { return await next(spec + ext, ctx); } catch {} }
    throw e;
  }
}`));
