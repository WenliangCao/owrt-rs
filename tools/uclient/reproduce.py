#!/usr/bin/env python3
"""Offline one-command build, differential, integration and timing recipe.

Use a Linux checkout at the review head with pinned cargo, rustc and crate
cache. Provide an SDK staging_dir, a public release SquashFS and three source
archives. Everything but the normal build cache is private to the new output
directory. Does not need binfmt, real endpoints, sudo, a chroot or a device.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile

from differential import early_c_stderr
from fixture import require

ROOT = Path(__file__).resolve().parents[2]
BASE = "545fb9bab4b39e5c90b9c37329215b68ca81a27f"
IMAGE = "c45689d41e3de807aeefd69b91e5b479a5f6e0938053b91901e905670d8d7ec6"
TARGET = "aarch64-unknown-linux-musl"
SDK_FLAGS = [
    "-Clink-arg=-fuse-ld=bfd",
    "-Clink-arg=-Wl,-z,max-page-size=4096",
    "-Clink-arg=-Wl,-z,now",
    "-Clink-arg=-Wl,-z,relro",
    "-Clink-arg=-Wl,-z,pack-relative-relocs",
]


def run(args, output=None, *, env=None, cwd=ROOT, log=None):
    if output is None:
        sp.run(args, env=env, cwd=cwd, check=True)
    else:
        with output.open("xb") as file:
            sp.run(args, env=env, cwd=cwd, check=True, stdout=file, stderr=log)
        return json.loads(output.read_text())


def cargo(action, component, *extra, guest=False, cwd=ROOT):
    env = os.environ.copy()
    if guest:
        env["RUSTFLAGS"] = " ".join(
            [
                "-Dwarnings",
                f"--remap-path-prefix={cwd}=/build",
                f"--remap-path-prefix={env['CARGO_HOME']}=/cargo",
                *SDK_FLAGS,
            ]
        )
        if component == "uclient/shared" and action == "test":
            env["OWRT_UCLIENT_TEST_QEMU"] = env["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER"]
    cmd = [
        "sh",
        ROOT / "tools/cargo.sh",
        action,
        "--manifest-path",
        f"components/{component}/Cargo.toml",
    ]
    if action != "fmt":
        cmd += ["--locked"]
    if guest:
        cmd += ["--target", TARGET]
    run([*cmd, *extra], env=env, cwd=cwd)


def cases(out):
    def records(arch):
        obj = json.loads((out / (arch + ".json")).read_text())
        other = json.loads((out / ("suite-" + arch + ".json")).read_text())
        for name, result in [(arch, obj), ("suite-" + arch, other)]:
            # Only C timing may differ between layouts. Require its full
            # diagnostic before removing those observations from the comparison.
            special = result.pop("c_early_rejections")
            require(len({e["name"] for e in special}) == len(special), "duplicate C diagnostic")
            for event in special:
                key = event["name"]
                row = next(r for r in result["cases"] if r["name"] == key)
                require(
                    row["path"] == "differential"
                    and row["status"] == 5
                    and row["requests"] == 0
                    and event["status"] == 4
                    and event["stderr"].encode() == early_c_stderr(key, arch == "guest"),
                    f"{name}: unexpected certificate diagnostic for {key}",
                )
                print(f"{name}: C rejected {key} in init_request (4; native 5)")
        require(obj == other, "layout parity")
        rows = {r["name"]: r for r in obj["cases"]}
        require(
            len(rows) == len(obj["cases"]) == obj["differential"] + obj["native_controls"],
            "case denominator",
        )
        return rows

    host, guest = records("host"), records("guest")
    require(host.keys() == guest.keys(), "missing gate")
    items = ["case\texit\trequests\thost\tguest\tstderr_host\tstderr_guest"]
    for k, h in host.items():
        g = guest[k]
        require((h["status"], h["requests"]) == (g["status"], g["requests"]), k)
        items.append(
            "\t".join(
                map(
                    str,
                    [
                        k,
                        h["status"],
                        h["requests"],
                        h["path"],
                        g["path"],
                        int(h["stderr"]),
                        int(g["stderr"]),
                    ],
                )
            )
        )
    (out / "cases.tsv").write_text("\n".join(items) + "\n")


def reproduce(a, work):
    require(hashlib.sha256(a.image.read_bytes()).hexdigest() == IMAGE, "expect v0.4.1 release root")
    require("huacnlee/cargo" in sp.check_output(["cargo", "-V"], text=True), "wrong cargo")
    require(not os.environ.get("CARGO_TARGET_DIR"), "use the shared cache")
    host = a.host or a.sdk / "host"
    (compiler,) = a.sdk.glob("toolchain-*/bin/aarch64-openwrt-linux-musl-gcc")
    prefix = compiler.parent
    build_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
    for key in ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "OWRT_UCLIENT_TEST_QEMU"]:
        os.environ.pop(key, None)
    os.environ.update(
        CARGO_HOME=str(build_home),
        CARGO_INCREMENTAL="0",
        CARGO_NET_OFFLINE="true",
        STAGING_DIR=str(a.sdk),
        STAGING_DIR_HOST=str(host),
        SOURCE_DATE_EPOCH="1797192260",
        CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=str(compiler),
        CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER=str(a.qemu),
        CC_aarch64_unknown_linux_musl=str(compiler),
        AR_aarch64_unknown_linux_musl=str(prefix / "aarch64-openwrt-linux-musl-ar"),
        TMPDIR=str(work),
        PYTHONDONTWRITEBYTECODE="1",
        LC_ALL="C",
    )
    os.environ.setdefault("CARGO_BUILD_JOBS", "2")
    run(["make", "check-toolchain"])
    run(["python3", "-B", "tools/check_python.py", "tools/uclient/test_report.py"])
    release = work / "root"
    run(
        [
            host / "bin/unsquashfs4",
            "-strict-errors",
            "-processors",
            "1",
            "-d",
            release,
            "-excludes",
            a.image,
            "dev/console",
        ]
    )
    baseline = work / "baseline"
    baseline.mkdir()
    data = sp.check_output(
        ["git", "archive", BASE, "components/httpd", "components/platform", "components/ubus"],
        cwd=ROOT,
    )
    sp.run(["tar", "-xf", "-"], input=data, cwd=baseline, check=True)
    cargo("build", "httpd", "--release", guest=True, cwd=baseline)
    for project in ["uclient", "uclient/shared"]:
        cargo("fmt", project, "--check")
        cargo("clippy", project, "--all-targets", "--", "-D", "warnings")
        cargo("test", project)
        cargo("test", project, "--tests", guest=True)
        cargo("build", project, "--release")
        cargo("build", project, "--release", guest=True)

    def test(name, *args):
        return [sys.executable, "-B", ROOT / "tools/uclient" / (name + ".py"), *args]

    control = work / "oracle"
    run(test("control", "--out", control, "--source", a.source))
    program = control / "uclient-fetch"
    run(
        test(
            "inventory",
            "--source",
            a.source,
            "--control",
            control,
            "--root",
            release,
            "--out",
            a.out,
        )
    )
    client = ROOT / "components/uclient"
    suite = client / "shared"
    arm = Path("target") / TARGET / "release"
    for arch, options, exe in [
        ("host", ["--control", program], suite / "target/release/httpd-rs"),
        ("guest", ["--qemu", a.qemu, "--root", release], suite / arm / "httpd-rs"),
    ]:
        run(test("differential", *options), a.out / (arch + ".json"))
        run(test("differential", *options, "--native", exe), a.out / ("suite-" + arch + ".json"))
    cases(a.out)
    run(test("operations", "--qemu", a.qemu), a.out / "operations.json")
    run(test("edge_observe", "--qemu", a.qemu, "--root", release), a.out / "edge-observed.json")
    run(
        [
            sys.executable,
            "-B",
            "packaging/uclient/matrix.py",
            "--host",
            host,
            "--image",
            a.image,
            "--base",
            baseline / "components/httpd" / arm / "httpd-rs",
            "--separate",
            client / arm / "uclient-fetch",
            "--shared",
            suite / arm / "httpd-rs",
            "--qemu",
            a.qemu,
        ],
        a.out / "matrix.json",
    )
    run(test("body_tail", "--control", program), a.out / "body-tail.json")
    if a.probe:
        run(test("control_probe", "--control", program), a.out / "control-probe.json")
        for exe, result in [
            (client / arm / "uclient-fetch", "guest-control-probe.json"),
            (suite / arm / "httpd-rs", "suite-guest-control-probe.json"),
        ]:
            run(
                test("control_probe", "--qemu", a.qemu, "--root", release, "--native", exe),
                a.out / result,
            )
        run(test("tls_probe", "--control", program), a.out / "tls-probe.json")
        run(test("tail_probe"), a.out / "tail-probe.json")
        run(test("edge_probe"), a.out / "edge-probe.json")
        run(test("edge_probe", "--held-out"), a.out / "edge-holdout.json")
    with (a.out / "series.log").open("xb") as log:
        run(
            test(
                "bench",
                "--control",
                program,
                "--root",
                release,
                "--qemu",
                a.qemu,
                "--memusage",
                a.memusage,
            ),
            a.out / "bench.json",
            log=log,
        )
    # Keep unrelated compilers out of the frozen ABBA interval. Price
    # rpcd Base64 extraction and the normal, unselected daemon separately.
    run(
        test("neighbors", "--host", host, "--image", a.image, "--qemu", a.qemu),
        a.out / "neighbors.json",
    )
    with (a.out / "MEASUREMENTS.md").open("xb") as md:
        sp.run(test("report", a.out), stdout=md, cwd=ROOT, check=True)


def absolute(value):
    return Path(value).resolve()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for key in ["source", "sdk", "image", "out", "qemu"]:
        p.add_argument("--" + key, type=absolute, required=True)
    p.add_argument("--host", type=absolute, help="SDK host-tools directory (default: SDK/host)")
    p.add_argument(
        "--memusage", type=absolute, default=Path("/usr/lib/x86_64-linux-gnu/libmemusage.so")
    )
    p.add_argument(
        "--probe",
        action="store_true",
        help="also rebuild historical TLS handshake and body-tail variants",
    )
    a = p.parse_args()
    a.out.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="work-", dir=a.out) as tmp:
        reproduce(a, Path(tmp))
    print("Successful run:", a.out)
