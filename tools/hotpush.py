#!/usr/bin/env python3
"""把某次 CI 构建的 libnomenus.so 推到手机上的 debug 通道，并提示重启。

用法：
    python3 tools/hotpush.py            # 最新一次成功的构建
    python3 tools/hotpush.py 46572369755
    python3 tools/hotpush.py --check    # 只报告要推哪次、多大，不上传

推完必须**完全重启 App** 才生效：已加载的 .so 卸不掉。
"""

import glob
import json
import os
import subprocess
import sys
import tempfile
import urllib.request
import zipfile

REPO = "Katsro/nomenus"
BASE = "http://127.0.0.1:7431"
TOKEN = "nls-7f3a91c2"
ABI = "arm64-v8a"


def gh(*args):
    return subprocess.run(
        ("gh",) + args, check=True, capture_output=True, text=True
    ).stdout.strip()


def latest_run():
    out = gh(
        "run", "list", "--repo", REPO, "--status", "success",
        "--limit", "1", "--json", "databaseId,displayTitle",
    )
    run = json.loads(out)[0]
    return str(run["databaseId"]), run["displayTitle"]


def fetch_so(run_id):
    tmp = tempfile.mkdtemp(prefix="hotpush-")
    gh("run", "download", run_id, "--repo", REPO, "-n", "nomenus-debug", "-D", tmp)
    apk = glob.glob(os.path.join(tmp, "*.apk"))[0]
    with zipfile.ZipFile(apk) as z:
        data = z.read(f"lib/{ABI}/libnomenus.so")
    return data, os.path.basename(apk)


def main():
    args = [a for a in sys.argv[1:]]
    check = "--check" in args
    args = [a for a in args if a != "--check"]

    if args:
        run_id, title = args[0], "(指定)"
    else:
        run_id, title = latest_run()

    data, apk = fetch_so(run_id)
    print(f"run {run_id}  {title}")
    print(f"{apk}  ->  lib/{ABI}/libnomenus.so  {len(data)} bytes")
    if check:
        return

    req = urllib.request.Request(f"{BASE}/so", data=data, method="POST")
    req.add_header("X-Token", TOKEN)
    req.add_header("X-Len", str(len(data)))
    with urllib.request.urlopen(req, timeout=60) as r:
        print(r.status, r.read().decode().strip())
    print("现在完全重启 App（进程要重开，切后台不算）")


if __name__ == "__main__":
    main()
