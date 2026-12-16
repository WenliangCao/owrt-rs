#!/usr/bin/env python3
"""Wireless station → AX3000T → wired iperf3 peer. Only record contacts the router."""

import argparse
import asyncio
from asyncio.subprocess import PIPE
from ipaddress import ip_address
import json
import os
from pathlib import Path
import re
import shlex
import sys
from time import monotonic

from evidence import compare, factors, flow_times, require, sample, soak, summarize, traffic, verify_build, verify_manifest, verify_pair


def metadata(text):
    result = {"buddy": []}
    for line in text.splitlines():
        key, value = line.split(maxsplit=1)
        if key == "Node":
            result["buddy"].append(value)
        else:
            require(key not in result, f"duplicate metadata field {key}")
            result[key] = value
    require(re.fullmatch("[a-f0-9]{64}", result["boot"]), "missing boot identity")
    return result


async def probe(peer, port, deadline):
    await asyncio.sleep(deadline - monotonic())
    start = monotonic()
    try:
        _, writer = await asyncio.wait_for(asyncio.open_connection(str(peer), port), 2)
    except OSError:
        return None, 1000 * (start - deadline)
    elapsed = monotonic() - start
    writer.close()
    return elapsed * 1000, 1000 * (start - deadline)


async def iperf(args, started):
    command = ["iperf3", "-c", str(args.peer), "-p", str(args.port), "--json-stream", "--forceflush", "-i", "0",
               "-P", str(args.streams), "-t", str(args.seconds), "-b", f"{args.mbps}M"]
    if args.mode != "up":
        command.append("-R" if args.mode == "down" else "--bidir")
    if args.protocol == "udp":
        command.extend(["-u", "-l", str(args.datagram)])
    # A bidirectional run can contain up to 256 per-socket results on one line.
    process = await asyncio.create_subprocess_exec(*command, stdout=PIPE, limit=1024 * 1024)
    try:
        data = {}
        async with asyncio.timeout(args.seconds + 15):
            async for line in process.stdout:
                event = json.loads(line)
                if event["event"] in ("start", "end"):
                    require(event["event"] not in data, "duplicate iperf3 event")
                    data[event["event"]] = event["data"]
                    if event["event"] == "start":
                        started.set()
            require(await process.wait() == 0 and data.keys() == {"start", "end"}, "iperf3 failed")
        return data
    finally:
        if process.returncode is None:
            process.kill()
            await process.wait()


async def capture(args, request):
    # One numbering space for all snapshots and iperf3. Discard addresses on return.
    identifiers = {}

    def name(endpoint):
        return identifiers.setdefault(endpoint, len(identifiers))

    async def samples(count, start, flows=()):
        rows = []
        for i in range(0, count + 1):
            await asyncio.sleep(start + i - monotonic())
            text = await request("flows" if i in flows else "sample")
            rows.append(sample(text, name))
        return rows

    plan = {k: vars(args)[k] for k in ("bed", "protocol", "mode", "streams", "seconds", "idle",
                                        "cool", "mbps", "datagram", "port", "probe_port")}
    plan["ip"] = args.peer.version
    before = metadata(await request("metadata"))
    verify_build(args.identity, args.image, before)
    idle = await samples(args.idle, monotonic())
    started = asyncio.Event()
    async with asyncio.TaskGroup() as tasks:
        measured = tasks.create_task(iperf(args, started))
        await started.wait()  # Skip socket setup, which grows with the number of test streams.
        start = monotonic()
        probes = [tasks.create_task(probe(args.peer, args.probe_port, start + 1 + i / 10))
                  for i in range((args.seconds - 2) * 10)]
        load = await samples(args.seconds, start, flow_times(args.seconds))
    times, lag = zip(*(p.result() for p in probes))
    cool = await samples(args.cool - 1, start + args.seconds + 1)
    after = metadata(await request("metadata"))
    return dict(plan=plan, image=args.image, identity=args.identity, before=before, after=after,
                idle=idle, load=load, cool=cool, connect_ms=times, max_probe_lag_ms=max(lag),
                traffic=traffic(measured.result(), args, name))


async def record(args):
    script = Path(__file__).with_name("read.sh").read_text()
    remote = shlex.join(["sh", "-c", script, "sh", f"{args.peer.exploded}:{args.port}"])
    ssh = await asyncio.create_subprocess_exec(
        "ssh", "-T", "-oBatchMode=yes", "-oConnectTimeout=10", "--", args.router, remote,
        stdin=PIPE, stdout=PIPE, limit=1024 * 1024)

    async def request(action):
        ssh.stdin.write((action + "\n").encode())
        async with asyncio.timeout(15):
            await ssh.stdin.drain()
            response = await ssh.stdout.readuntil(b"END\n")
        return response[:-4].decode()

    try:
        data = await capture(args, request)
        ssh.stdin.close()
        require(await asyncio.wait_for(ssh.wait(), 5) == 0, "observer failed")
        return data
    finally:
        if ssh.returncode is None:
            ssh.kill()
            await ssh.wait()


async def sink(args):
    server = await asyncio.start_server(lambda _, writer: writer.close(), str(args.peer), args.port)
    async with server:
        await server.serve_forever()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="cmd", required=True)
    listener = commands.add_parser("sink", help="accept latency probes on the isolated wired peer")
    listener.add_argument("peer", type=ip_address)
    listener.add_argument("--port", type=int, default=5202)
    capture_cmd = commands.add_parser("record", help="measure the current configuration without changing it")
    capture_cmd.add_argument("router", help="SSH destination")
    capture_cmd.add_argument("peer", type=ip_address)
    capture_cmd.add_argument("output", type=Path)
    capture_cmd.add_argument("--image", required=True, help="SHA-256 of the installed image")
    capture_cmd.add_argument("--identity", type=Path, required=True, help="offline build identity JSON")
    capture_cmd.add_argument("--bed", required=True, help="lab setup ID, no personal data")
    capture_cmd.add_argument("--mode", choices=["up", "down", "both"], default="both")
    capture_cmd.add_argument("--protocol", choices=["tcp", "udp"], default="tcp")
    capture_cmd.add_argument("--port", type=int, default=5201)
    capture_cmd.add_argument("--probe-port", type=int, default=5202)
    capture_cmd.add_argument("--streams", type=int, default=1)
    capture_cmd.add_argument("--mbps", type=int, default=0, help="per stream, 0 for unlimited TCP")
    capture_cmd.add_argument("--datagram", type=int, default=1200)
    capture_cmd.add_argument("--seconds", type=int, default=120)
    capture_cmd.add_argument("--idle", type=int, default=30)
    capture_cmd.add_argument("--cool", type=int, default=60)
    pair = commands.add_parser("pair", help="verify matched performance and RX snapshot manifests")
    pair.add_argument("normal", type=Path)
    pair.add_argument("diagnostic", type=Path)
    commands.add_parser("show").add_argument("file", type=Path)
    compare_cmd = commands.add_parser("compare", help="A B B A, repeatable")
    compare_cmd.add_argument("files", nargs="+", type=Path)
    compare_cmd.add_argument("--controls", action="store_true", help="allow intentional WED or HFO off")
    commands.add_parser("factors", help="same-image WED × HFO memory differences, four windows per block").add_argument(
        "files", nargs="+", type=Path)
    commands.add_parser("soak", help="ordered windows, per-boot coverage and cooldown trends").add_argument(
        "files", nargs="+", type=Path)
    args = parser.parse_args()
    if args.cmd == "pair":
        normal, diagnostic = (json.loads(path.read_text()) for path in (args.normal, args.diagnostic))
        verify_pair(normal, diagnostic)
        print("WED-PAIR-PASS", normal["ops"], normal["image"], diagnostic["image"])
        return 0
    if args.cmd == "sink":
        return asyncio.run(sink(args))
    if args.cmd == "record":
        require(1 <= args.streams <= 128 and 8 <= args.seconds <= 600
                and 1 <= args.idle <= 600 and 1 <= args.cool <= 600,
                "expected 1..128 streams, 8..600 seconds, 1..600 seconds idle and cooldown")
        require(0 < args.port < 65536 and 0 < args.probe_port < 65536 and args.port != args.probe_port,
                "expected different test and probe ports")
        require(args.mbps >= 0 and (args.protocol == "tcp" or args.mbps and 64 <= args.datagram <= 1452),
                "UDP needs --mbps per stream and a 64..1452 byte payload")
        require(re.fullmatch("[0-9a-f]{64}", args.image), "expected lowercase image SHA-256")
        args.identity = json.loads(args.identity.read_text())
        verify_manifest(args.identity, args.image)
        os.umask(0o077)
        # Reserve a fresh output before sending any traffic. Incomplete files cannot be replayed.
        with args.output.open("x") as out:
            run = asyncio.run(record(args))
            json.dump(run, out, allow_nan=False)
        report = summarize(run)
    elif args.cmd == "show":
        report = summarize(json.loads(args.file.read_text()))
    elif args.cmd == "soak":
        report = soak(json.loads(file.read_text()) for file in args.files)
    else:
        runs = [json.loads(file.read_text()) for file in args.files]
        report = factors(runs) if args.cmd == "factors" else compare(runs, controls=args.controls)
    print(json.dumps(report, allow_nan=False, indent=2))
    return int(any(report["issues"]))


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, asyncio.IncompleteReadError, ExceptionGroup) as error:
        sys.exit(f"incomplete measurement: {error}")
