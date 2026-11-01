// Best-effort removal of credential-shaped text before diagnostics leave the app.
// A pattern list cannot prove that every secret is gone, so the UI asks people to
// review copied text instead of promising it is clean.

const KEY = String.raw`[\w.-]*(?:token|secret|passw(?:or)?d|pwd|api[_-]?key|access[_-]?key|private[_-]?key|client[_-]?secret|credential|cookie|session[_-]?id|signature)[\w.-]*`;

type Rule = [RegExp, string | ((...m: string[]) => string)];
const RULES: Rule[] = [
  // JSON Web Tokens and similar dotted base64url blobs.
  [/eyJ[\w-]{6,}(?:\.[\w-]+)*/g, "[redacted]"],
  // Credentials inside URLs: scheme://user:password@host keeps the user, hides the password.
  [/\b([a-z][a-z0-9+.-]*:\/\/)([^\s/:@'"]*):([^\s/@'"]+)@/gi, "$1$2:[redacted]@"],
  // Authorization headers, with or without a scheme word, of any length.
  [/\b(authorization|proxy-authorization)(["']?\s*[:=]\s*["']?)(?:(bearer|basic|token|digest)\s+)?[^\s"',;]+/gi,
    (_m, name, sep, scheme) => `${name}${sep}${scheme ? `${scheme} ` : ""}[redacted]`],
  // A bare "Bearer <value>" anywhere else.
  [/\b(bearer)\s+(?!\[redacted\])[^\s"',;]+/gi, "$1 [redacted]"],
  // key=value, key: value and "key": "value" where the key names a secret.
  [new RegExp(String.raw`\b(${KEY})(["']?\s*[:=]\s*["']?)(?!\[redacted\])([^\s"',;&]+)`, "gi"), "$1$2[redacted]"],
  // Secret-looking query parameters.
  [/([?&](?:key|sig|code|auth|access_token|refresh_token)=)[^&\s"']+/gi, "$1[redacted]"],
  // Long opaque strings (API tokens, tunnel secrets). UUIDs are shorter and stay readable.
  [/\b[A-Za-z0-9_-]{40,}\b/g, "[redacted]"],
];

export function redact(text: string): string {
  return RULES.reduce((out, [re, to]) => out.replace(re, to as string), text);
}
