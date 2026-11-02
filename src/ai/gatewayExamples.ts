// Examples shown on the API & integrations page. They use only routes the gateway implements.
export type ExampleLanguage = 'curl' | 'javascript' | 'python';

export function buildExample(language: ExampleLanguage, url: string, assistantId: string): string {
  if (language === 'curl') {
    return `# The key comes from an environment variable, never from the URL.
curl -s "${url}/v1/conversations" \\
  -H "Authorization: Bearer $HOSTIFY_API_KEY" \\
  -H "Content-Type: application/json" \\
  -d '{"assistantId":"${assistantId}","externalId":"customer-123"}'

# Use the returned id. Add "stream":true for server-sent events.
curl -s "${url}/v1/conversations/CONVERSATION_ID/messages" \\
  -H "Authorization: Bearer $HOSTIFY_API_KEY" \\
  -H "Content-Type: application/json" \\
  -d '{"content":"What is your returns policy?"}'

# Compatible chat endpoint. This is stateless and is not full OpenAI compatibility.
curl -s "${url}/v1/chat/completions" \\
  -H "Authorization: Bearer $HOSTIFY_API_KEY" \\
  -H "Content-Type: application/json" \\
  -d '{"model":"assistant:${assistantId}","messages":[{"role":"user","content":"Hello"}]}'`;
  }
  if (language === 'javascript') {
    return `// Run this on your backend. Do not put the key in browser code.
const url = "${url}";
const headers = {
  Authorization: \`Bearer \${process.env.HOSTIFY_API_KEY}\`,
  "Content-Type": "application/json",
};

const conversation = await (await fetch(\`\${url}/v1/conversations\`, {
  method: "POST",
  headers,
  body: JSON.stringify({ assistantId: "${assistantId}", externalId: "customer-123" }),
})).json();

const response = await fetch(\`\${url}/v1/conversations/\${conversation.id}/messages\`, {
  method: "POST",
  headers,
  body: JSON.stringify({ content: "What is your returns policy?" }),
  signal: AbortSignal.timeout(120_000),
});
const reply = await response.json();
if (!response.ok) throw new Error(reply.error.code);

// A handoff is data for your backend. Hostify does not notify anyone.
if (reply.result.kind === "handoff") console.log("Route to a person:", reply.result.reason);
console.log(reply.content, reply.references);`;
  }
  return `# Run this on your backend. Do not put the key in browser code.
import json, os, urllib.request

URL = "${url}"
KEY = os.environ["HOSTIFY_API_KEY"]

def post(path, body):
    request = urllib.request.Request(
        URL + path,
        data=json.dumps(body).encode(),
        headers={"Authorization": f"Bearer {KEY}", "Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=120) as response:
        return json.load(response)

conversation = post("/v1/conversations", {"assistantId": "${assistantId}", "externalId": "customer-123"})
reply = post(f"/v1/conversations/{conversation['id']}/messages", {"content": "What is your returns policy?"})

# A handoff is data for your backend. Hostify does not notify anyone.
if reply["result"]["kind"] == "handoff":
    print("Route to a person:", reply["result"].get("reason"))
print(reply["content"], reply["references"])`;
}
