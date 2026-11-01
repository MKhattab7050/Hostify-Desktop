// Run: node --test tests/unit  (Node 22.18+/24 strips TypeScript types natively.)
// All values below are dummies.
import { test } from "node:test";
import assert from "node:assert/strict";
import { redact } from "../../src/lib/redact.ts";

const hidden = (input: string, secret: string) => {
  const out = redact(input);
  assert.ok(!out.includes(secret), `"${secret}" leaked in: ${out}`);
  return out;
};

test("short bearer tokens are removed from Authorization headers", () => {
  assert.equal(hidden("Authorization: Bearer dummyAbc123", "dummyAbc123"), "Authorization: Bearer [redacted]");
  hidden("authorization=Basic ZHVtbXk6ZHVtbXk=", "ZHVtbXk6ZHVtbXk");
  hidden('{"Authorization":"Bearer x1"}', "x1\"");
  hidden("curl -H 'Authorization: tok9'", "tok9");
  hidden("sent bearer q", " q");
});

test("passwords inside connection URLs are removed, user and host stay", () => {
  const out = hidden("DATABASE_URL=mysql://app:hunter2dummy@127.0.0.1:3306/shop", "hunter2dummy");
  assert.match(out, /app:\[redacted\]@127\.0\.0\.1:3306\/shop/);
  hidden("postgres://u:p4ss@db/x", "p4ss");
  hidden("redis://:onlypass@cache:6379", "onlypass");
  hidden("https://user:pa%40ss@example.com/path", "pa%40ss");
});

test("key/value secrets in env, JSON and query strings", () => {
  hidden("DB_PASSWORD=s3cr3t", "s3cr3t");
  hidden('{"password": "short"}', "short");
  hidden("CF_API_TOKEN: abc", ": abc");
  hidden("client_secret='zz'", "zz");
  hidden("GET /cb?code=dummycode&state=1", "dummycode");
  hidden("https://x.test/a?access_token=tkn1&b=2", "tkn1");
  hidden("Set-Cookie: session_id=sess42; Path=/", "sess42");
});

test("long opaque tokens and JWTs are removed", () => {
  hidden(`tunnel ${"A".repeat(48)} ok`, "A".repeat(48));
  hidden("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig", "eyJzdWIiOiIxIn0");
});

test("ordinary diagnostics stay readable", () => {
  const text = "Deployment 3f2b1c9e-1d2a-4b7c-9e0f-112233445566 State published\nHostname shop.example.com\nTunnel connected true, connections 4";
  assert.equal(redact(text), text);
  assert.equal(redact("http://127.0.0.1:18080/health"), "http://127.0.0.1:18080/health");
});

test("redaction is idempotent", () => {
  const once = redact("Authorization: Bearer abc and mysql://a:b@h/d");
  assert.equal(redact(once), once);
});
