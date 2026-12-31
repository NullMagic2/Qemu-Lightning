#!/usr/bin/env python3
"""Read VM display and Venus counters twice. No guest agent or screen capture."""
import json
import os
from pathlib import Path
import socket
import time

COUNTERS = (
    "gpu-frames", "cpu-frames", "gdi-published-frames", "cpu-damage-frames",
    "gpu-invalid-frames", "gpu-read-ns-total", "cpu-published-bytes", "gdi-readback-bytes",
    "venus-ring-requests", "venus-ring-posted", "venus-ring-bql-bounces",
    "venus-ring-faults", "venus-ring-failed-entries", "venus-worker-losses",
)
FLAGS = ("gpu-scanout", "venus-ring-iothread", "gpu-last-error")


def read_counters(ask):
    cpus = ask("query-cpus-fast")
    for root in ("/machine/peripheral-anon", "/machine/peripheral", "/machine/unattached"):
        for entry in ask("qom-list", path=root):
            if entry["type"] == "child<lightning-pci>":
                path = root + "/" + entry["name"]
                names = {item["name"] for item in ask("qom-list", path=path)}
                return cpus, {name: ask("qom-get", path=path, property=name)
                              for name in COUNTERS + FLAGS if name in names}
    raise RuntimeError("No lightning-pci device found")


def ticks(path):
    # After the last ')' the first item is field 3, the process state.
    return path.read_text().rsplit(")", 1)[1].split()


def sample(endpoint):
    meta = json.loads(endpoint.with_name("process.json").read_text())
    pid = meta["pid"]
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(2)
        sock.connect(str(endpoint))
        with sock.makefile("rb") as reader:
            if "QMP" not in json.loads(reader.readline()):
                raise RuntimeError("Missing QMP greeting")
            proc = Path("/proc") / str(pid)
            if ticks(proc / "stat")[19] != str(meta["start"]):
                raise RuntimeError("VM process changed")

            def ask(command, **args):
                req = {"execute": command, "arguments": args, "id": "profile"}
                sock.sendall(json.dumps(req).encode() + b"\r\n")
                while True:
                    reply = json.loads(reader.readline())
                    if reply.get("id") == "profile":
                        if "error" in reply:
                            raise RuntimeError(reply["error"]["desc"])
                        return reply["return"]

            ask("qmp_capabilities")
            if not ask("query-status")["running"]:
                raise RuntimeError("VM is paused or stopped")
            cpus, values = read_counters(ask)
    usage = {}
    for cpu in cpus:
        fields = ticks(proc / "task" / str(cpu["thread-id"]) / "stat")
        usage[cpu["cpu-index"]] = int(fields[11]) + int(fields[12])
    return (pid, meta["start"]), time.monotonic(), values, usage


def report(first, second):
    ident, start, before, cpu0 = first
    other, end, after, cpu1 = second
    dt = end - start
    if ident != other or dt <= 0 or cpu0.keys() != cpu1.keys():
        raise RuntimeError("VM changed during sample")
    print(f"VM counters over {dt:.2f}s (display updates can differ from Aquarium FPS)")
    scale = 100 / (os.sysconf("SC_CLK_TCK") * dt)
    print("vCPU usage", " ".join(f"{i}={(cpu1[i]-cpu0[i])*scale:.0f}%" for i in sorted(cpu1)))
    print(" ".join(f"{key}={after[key]}" for key in FLAGS if key in after))
    for key in COUNTERS:
        if key not in before or key not in after:
            continue
        diff = after[key] - before[key]
        if diff < 0:
            print(key, "counter reset")
        elif key.endswith("-bytes"):
            print(key, f"{diff / dt / 2**20:.1f} MiB/s")
        elif key.endswith("-ns-total"):
            print(key, f"{diff / dt / 1e6:.2f} ms/s")
        else:
            print(key, f"{diff / dt:.2f}/s")


if __name__ == "__main__":
    uid = os.getuid()
    paths = [p for p in Path("/tmp").glob(f"qlm-{uid}-*/*/qmp")
             if p.is_socket() and p.stat().st_uid == uid and p.parent.stat().st_uid == uid]
    if not paths:
        raise SystemExit("No Qemu-Lightning monitor for this user")
    success = False
    for endpoint in paths:
        try:
            first = sample(endpoint)
            time.sleep(5)  # Leave the monitor free while sampling.
            report(first, sample(endpoint))
            success = True
        except (OSError, ValueError, KeyError, RuntimeError) as error:
            print("Could not sample VM —", error)
    raise SystemExit(0 if success else 1)
