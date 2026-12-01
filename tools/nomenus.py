#!/usr/bin/env python3
"""nomenus 的外部控制端：CLI 与 MCP 服务器共用一份实现。

直接当命令行用：
    python3 tools/nomenus.py ping
    python3 tools/nomenus.py log
    python3 tools/nomenus.py run '$log { $cast 42 }'
    python3 tools/nomenus.py push              # 推最新一次 CI 构建的 .so
    python3 tools/nomenus.py push 46572369755

当 MCP 服务器用（stdio，换行分隔的 JSON-RPC）：
    python3 tools/nomenus.py mcp

游戏侧只认 127.0.0.1:7431 上的最小 HTTP，所以这里不需要任何 SDK。
"""

import json
import os
import socket
import sys
import urllib.error
import urllib.request

HOST = "127.0.0.1"
PORT = 7431
TOKEN = os.environ.get("NOMENUS_TOKEN", "nls-7f3a91c2")
BASE = f"http://{HOST}:{PORT}"


def http(path, method="GET", body=None, timeout=8):
    data = body.encode() if isinstance(body, str) else body
    req = urllib.request.Request(BASE + path, data=data, method=method)
    req.add_header("X-Token", TOKEN)
    if data:
        req.add_header("X-Len", str(len(data)))
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return r.read().decode("utf-8", "replace")
    except urllib.error.HTTPError as e:
        return f"error: HTTP {e.code} {e.read().decode('utf-8', 'replace')}".strip()
    except Exception as e:  # noqa: BLE001
        return f"error: {type(e).__name__}: {e}"


def alive():
    s = socket.socket()
    s.settimeout(2)
    try:
        return s.connect_ex((HOST, PORT)) == 0
    finally:
        s.close()


def ping():
    if not alive():
        return "down: 端口不通（App 没起，或 debug 通道没开）"
    return http("/ping").strip() or "down: 连上了但没回包"


def readout():
    if not alive():
        return "down: 端口不通"
    return http("/readout")


def run(line):
    if not alive():
        return "down: 端口不通"
    if not line.strip().startswith("$"):
        return "error: 一行 nomilis 必须以 $ 开头"
    return http("/cmd", "POST", line)


def push(run_id=None):
    import glob
    import subprocess
    import tempfile
    import zipfile

    repo = "Katsro/nomenus"
    if run_id is None:
        out = subprocess.run(
            ("gh", "run", "list", "--repo", repo, "--status", "success",
             "--limit", "1", "--json", "databaseId"),
            capture_output=True, text=True, check=True,
        ).stdout
        run_id = str(json.loads(out)[0]["databaseId"])

    tmp = tempfile.mkdtemp(prefix="nomenus-push-")
    subprocess.run(("gh", "run", "download", run_id, "--repo", repo,
                    "-n", "nomenus-debug", "-D", tmp), check=True,
                   capture_output=True)
    apk = glob.glob(os.path.join(tmp, "*.apk"))[0]
    with zipfile.ZipFile(apk) as z:
        data = z.read("lib/arm64-v8a/libnomenus.so")

    if not alive():
        return f"down: 端口不通（已备好 run {run_id} 的 {len(data)} 字节，但推不进去）"
    msg = http("/so", "POST", data, timeout=60).strip()
    return f"run {run_id} / {len(data)} bytes\n{msg}"


# ---------------------------------------------------------------- MCP

TOOLS = [
    {
        "name": "ping",
        "description": "探活：游戏进程是否在跑、debug 通道是否可用。",
        "inputSchema": {"type": "object", "properties": {}},
    },
    {
        "name": "readout",
        "description": "取走游戏的日志环形缓冲（取走即清空）。",
        "inputSchema": {"type": "object", "properties": {}},
    },
    {
        "name": "run",
        "description": "在游戏里执行一行 nomilis 脚本，返回这次输出。",
        "inputSchema": {
            "type": "object",
            "properties": {"line": {"type": "string", "description": "以 $ 开头的一行"}},
            "required": ["line"],
        },
    },
    {
        "name": "push_so",
        "description": "把某次 CI 构建的 libnomenus.so 推进游戏的热更目录（需重启 App 生效）。",
        "inputSchema": {
            "type": "object",
            "properties": {"run_id": {"type": "string", "description": "留空取最新成功构建"}},
        },
    },
]


def call_tool(name, args):
    if name == "ping":
        return ping()
    if name == "readout":
        return readout()
    if name == "run":
        return run(args.get("line", ""))
    if name == "push_so":
        return push(args.get("run_id") or None)
    return f"error: 未知工具 {name}"


def send(msg):
    sys.stdout.write(json.dumps(msg, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def mcp():
    for raw in sys.stdin:
        raw = raw.strip()
        if not raw:
            continue
        try:
            req = json.loads(raw)
        except json.JSONDecodeError:
            continue
        method = req.get("method")
        rid = req.get("id")

        if method == "initialize":
            send({"jsonrpc": "2.0", "id": rid, "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "nomenus", "version": "0.1.0"},
            }})
        elif method == "tools/list":
            send({"jsonrpc": "2.0", "id": rid, "result": {"tools": TOOLS}})
        elif method == "tools/call":
            params = req.get("params", {})
            try:
                text = call_tool(params.get("name"), params.get("arguments", {}))
            except urllib.error.HTTPError as e:
                text = f"error: HTTP {e.code} {e.read().decode('utf-8', 'replace')}"
            except Exception as e:  # noqa: BLE001
                text = f"error: {e}"
            send({"jsonrpc": "2.0", "id": rid, "result": {
                "content": [{"type": "text", "text": text}],
                "isError": text.startswith("error"),
            }})
        elif rid is not None:
            send({"jsonrpc": "2.0", "id": rid,
                  "error": {"code": -32601, "message": f"unknown method {method}"}})


def main():
    argv = sys.argv[1:]
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__)
        return
    cmd, rest = argv[0], argv[1:]
    if cmd == "mcp":
        mcp()
    elif cmd == "ping":
        print(ping())
    elif cmd == "log":
        print(readout())
    elif cmd == "run":
        print(run(" ".join(rest)))
    elif cmd == "push":
        print(push(rest[0] if rest else None))
    else:
        print(f"unknown command {cmd}", file=sys.stderr)
        sys.exit(2)


if __name__ == "__main__":
    main()
