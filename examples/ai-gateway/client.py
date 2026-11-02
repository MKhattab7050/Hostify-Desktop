"""Streaming client for the Hostify AI gateway. Python 3.9 or newer, standard library only.

    HOSTIFY_API_KEY=...  HOSTIFY_ASSISTANT_ID=...  python client.py "What is your returns policy?"

Run this on a backend. Do not put the key in browser code.
"""
import json
import os
import sys
import urllib.error
import urllib.request

URL = os.environ.get("HOSTIFY_URL", "http://127.0.0.1:18434")
KEY = os.environ["HOSTIFY_API_KEY"]
ASSISTANT = os.environ["HOSTIFY_ASSISTANT_ID"]
TIMEOUT = float(os.environ.get("HOSTIFY_TIMEOUT_SECONDS", "120"))


def request(path, body):
    return urllib.request.urlopen(
        urllib.request.Request(
            URL + path,
            data=json.dumps(body).encode("utf-8"),
            headers={"Authorization": f"Bearer {KEY}", "Content-Type": "application/json"},
        ),
        timeout=TIMEOUT,
    )


def main(question):
    # Windows consoles may not default to UTF-8, and replies can be in Arabic.
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    try:
        with request("/v1/conversations", {"assistantId": ASSISTANT, "externalId": "python-example"}) as response:
            conversation = json.load(response)["id"]
        event = None
        with request(f"/v1/conversations/{conversation}/messages", {"content": question, "stream": True}) as stream:
            for raw in stream:
                line = raw.decode("utf-8").rstrip("\r\n")
                if line.startswith("event: "):
                    event = line[7:]
                elif line.startswith("data: "):
                    data = json.loads(line[6:])
                    if event == "delta":
                        print(data["text"], end="", flush=True)
                    elif event == "done":
                        print()
                        print("kind:", data["result"]["kind"] if data.get("result") else None)
                        print("status:", data["status"])
                        print("sources:", [item["sourceName"] for item in data["references"] if item["cited"]])
                        # A handoff is data for your backend. Hostify does not notify anyone.
                        return 0
                    elif event == "error":
                        print()
                        print("failed:", data["error"]["code"], file=sys.stderr)
                        return 1
    except urllib.error.HTTPError as error:
        # Every failure has the same shape. 429 and queue_full carry Retry-After.
        failure = json.load(error)["error"]
        print("refused:", error.code, failure["code"], "retry-after:", error.headers.get("Retry-After"), file=sys.stderr)
        return 1
    except OSError:
        print("unavailable: the gateway did not answer", file=sys.stderr)
        return 1
    print("failed: the stream ended without a result", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main(" ".join(sys.argv[1:]) or "Hello"))
