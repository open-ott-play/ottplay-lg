#!/usr/bin/env python3
"""Run the Classic UI capture scenario on THIS machine, for parity work.

`tests/ott_classic_ui.py` is deliberately gated to a GitHub-hosted Linux runner:
its receipts are CI evidence, and a run anywhere else must not be able to
resemble one. Parity work still needs the same populated Classic screens locally,
which is what this does — it imports that scenario and drives the host simulator
with a local M3U fixture, writing everything under `--out` and nothing else.

The output is NOT acceptance evidence: `receipt.json` says
`"evidence": "local parity capture, not CI acceptance"` and no platform claim is
made. Compare its captures with the reference player by eye or by pixel metrics.

It reaches the populated Classic channel list (`boot`, `providers-classic`,
`profiles-classic`, `channel-list-classic`) and stops there: the CI scenario
opens the Menu and everything after it with pointer clicks at fixed 1920x1080
coordinates, which a host window maps differently. Those deeper screens stay
CI-only on purpose — do not paper over the difference by substituting keys,
which changes what the scenario proves.

Usage:
    make sim-macos
    python3 tools/classic-ui-local.py --out /tmp/classic-local
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tests"))

import ott_classic_ui as oc  # noqa: E402

# The renderer stages under its platform name; the CI driver names the Linux one.
RENDERER = "libass-plx.0.dylib" if sys.platform == "darwin" else "libass-plx-host.so.0"
ASSETS = tuple(RENDERER if name == "libass-plx-host.so.0" else name for name in oc.ASSETS)


def git_value(*args: str) -> str:
    try:
        return subprocess.check_output(["git", "-C", str(ROOT), *args], timeout=10).decode().strip()
    except (OSError, subprocess.SubprocessError):
        return ""


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--sim", type=Path, default=ROOT / "rust-modules/target-sim/debug/plxnative-sim")
    parser.add_argument("--assets", type=Path, default=ROOT / "pkg")
    parser.add_argument("--timeout", type=int, default=240)
    args = parser.parse_args()
    if not 60 <= args.timeout <= 600:
        parser.error("timeout must be between 60 and 600 seconds")

    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    sim, source_assets = args.sim.resolve(strict=True), args.assets.resolve(strict=True)
    runtime, assets, state = (out / name for name in ("runtime", "assets", "state"))
    for directory in (runtime, assets, state):
        directory.mkdir(exist_ok=True)
        os.chmod(directory, 0o700)
    for name in ASSETS:
        source = source_assets / name
        if source.is_file():
            shutil.copyfile(source, assets / name)
    for required in ("appfont.ttf", "appfont-bold.ttf", RENDERER):
        if not (assets / required).is_file():
            print(f"missing renderer asset {required}; run `make libass-host` and `make sim-macos`", file=sys.stderr)
            return 2

    receipt = {"schema": 1, "evidence": "local parity capture, not CI acceptance",
               "status": "INCOMPLETE", "visual_verdict": "NOT_REVIEWED",
               "source_commit": git_value("rev-parse", "HEAD"),
               "source_diff_sha256": oc.hashlib.sha256(
                   subprocess.check_output(["git", "-C", str(ROOT), "diff", "HEAD", "--"], timeout=10)
                   if git_value("rev-parse", "HEAD") else b"").hexdigest(),
               "required_captures": list(oc.REQUIRED), "supplementary_captures": list(oc.SUPPLEMENTARY),
               "inputs": [], "writes": [], "captures": [], "cleanup": {}}
    server = oc.Playlist()
    server.thread.start()
    # A sanitized environment: no inherited PLXNATIVE_*/OTTPLAY_* override may reach
    # the fixture boot (the fixture refuses them) and no production account is set.
    env = {key: value for key, value in os.environ.items()
           if not key.startswith(("PLXNATIVE_", "OTTPLAY_", "OTTP_", "PLX_"))}
    env.update(PLXNATIVE_RUNTIME_DIR=str(runtime), PLXNATIVE_APP_DIR=str(assets),
               PLXNATIVE_WIN="1920x1080", PLXNATIVE_SHOT=str(runtime / "capture.png"),
               LC_ALL="C.UTF-8", LANG="C.UTF-8", LC_MESSAGES="C.UTF-8")
    argv = [str(sim), "--fixture-state", str(state), "--fixture-create", "127.0.0.1", str(server.server_port)]
    run = oc.SimRun(sim, server.server_port, {"plxnative-focus": ""}, runtime, token=None,
                    argv=argv, environment=env, log_path=out / "process.log")
    scenario = oc.Scenario(run, out, server, time.monotonic() + args.timeout - 15, receipt)
    try:
        scenario.run()
        receipt["status"] = "CAPTURED_REQUIRES_VISUAL_REVIEW"
    except Exception as error:  # noqa: BLE001 - a partial run is still worth writing out
        receipt["error"] = f"{type(error).__name__}: {error}"
    finally:
        run.close()
        server.shutdown()
    (out / "receipt.json").write_text(json.dumps(receipt, indent=1))
    print(json.dumps({"status": receipt["status"], "error": receipt.get("error"),
                      "captures": [item["id"] for item in receipt["captures"]]}, indent=1))
    return 0 if receipt["status"].startswith("CAPTURED") else 1


if __name__ == "__main__":
    sys.exit(main())
