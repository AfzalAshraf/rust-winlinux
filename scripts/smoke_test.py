#!/usr/bin/env python3
"""End-to-end smoke test for win-agent-sandbox over MCP stdio.

Usage: scripts/smoke_test.py <exe> [daemon-binary]

Needs wine, Xvfb and a window manager on the host (use the Docker image).
Sends create_session -> observe_screen -> destroy_session and fails on any error.
"""
import base64, json, subprocess, sys, time

exe = sys.argv[1]
binary = sys.argv[2] if len(sys.argv) > 2 else "target/release/win-agent-sandbox"

proc = subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
next_id = 0

def call(method, params):
    global next_id
    next_id += 1
    proc.stdin.write(json.dumps({"jsonrpc": "2.0", "id": next_id, "method": method, "params": params}) + "\n")
    proc.stdin.flush()
    line = proc.stdout.readline()
    if not line:
        sys.exit("daemon closed stdout")
    resp = json.loads(line)
    if "error" in resp:
        sys.exit(f"{method} failed: {resp['error']}")
    return resp["result"]

def tool(name, args):
    result = call("tools/call", {"name": name, "arguments": args})
    if result.get("isError"):
        sys.exit(f"{name} returned error: {result}")
    return result

def tool_json(name, args):
    # Text results are JSON documents in the first text content block.
    return json.loads(tool(name, args)["content"][0]["text"])

try:
    call("initialize", {})
    created = tool_json("create_session", {"exe_path": exe, "resolution": {"width": 1280, "height": 720}})
    sid = created["id"]
    print("session", sid, "created")
    time.sleep(3)  # give the window time to appear
    result = tool("observe_screen", {"session_id": sid, "format": "jpeg", "scale": 1.0})
    block = result["content"][0]
    if block.get("type") != "image":
        sys.exit(f"observe_screen returned unexpected content: {block}")
    data = base64.b64decode(block["data"])
    with open("smoke-screenshot.jpg", "wb") as f:
        f.write(data)
    print("screenshot", len(data), "bytes;", block.get("caption"))
    done = tool_json("destroy_session", {"session_id": sid})
    print("cleaned_up", done["cleaned_up"])
    if not done["cleaned_up"]:
        sys.exit("destroy_session did not clean up")
    print("SMOKE TEST PASSED")
finally:
    proc.stdin.close()
    proc.wait(timeout=30)
