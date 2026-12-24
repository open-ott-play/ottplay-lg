#!/usr/bin/env python3
"""SIGKILL during playback must not lose the session or wedge the next launch.

Drives the real simulator (`plxnative-sim`) against a synthetic Plex media fixture:
start playback, wait for the player's Playing heartbeat, kill -9 the simulator, then
restart it on the same runtime directory and check that it launches again, keeps its
persisted JSON state valid (auth.json, lastplace.json, ...) and plays the item again.

Generate media with tests/fixtures/make_fixtures.py --only mockverify --out <directory>,
then run this with --sim rust-modules/target-sim/debug/plxnative-sim --media <directory>.
No television, household credentials, or external Plex account is used.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import tempfile
import time

import mock_pms
from paging_link import SimRun

REPO = Path(__file__).resolve().parent.parent
STATE_FILES = ("auth.json", "lastplace.json", "telemetry.json")


def snapshot_state(runtime: Path) -> dict:
    """SHA-256 and validity of each persisted JSON state file, never their contents."""
    out = {}
    for name in STATE_FILES:
        path = runtime / name
        if not path.is_file():
            continue
        data = path.read_bytes()
        json.loads(data.decode("utf-8"))
        out[name] = (hashlib.sha256(data).hexdigest(), len(data))
    return out


def wait(sim: SimRun, output: Path, pattern: str, after: float = 0, timeout: float = 25):
    stamp = sim.wait_for(pattern, timeout, after=after)
    if stamp is None:
        raise AssertionError(f"timed out waiting for {pattern!r}; evidence: {output}")
    return stamp


def launch_playing(binary: Path, port: int, runtime: Path, assets: Path, output: Path) -> SimRun:
    env = dict(os.environ, PLXNATIVE_APP_DIR=str(assets))
    sim = SimRun(binary.resolve(), port, {
        "plxnative-plextv": f"http://127.0.0.1:{port}",
        "plxnative-discover": f"http://127.0.0.1:{port}",
        "plxnative-clocksink": "", "plxnative-noidle": "", "plxnative-focus": "",
        "plxnative-play": str(mock_pms.V1_RATING_KEY),
    }, runtime, environment=env)
    wait(sim, output, r"boot: dev token")
    wait(sim, output, rf"playing item: rk={mock_pms.V1_RATING_KEY} ")
    wait(sim, output, r"loop=.*route=player .*pos=\d+s")
    return sim


def verify(binary: Path, media: Path, output: Path, cycles: int):
    output.mkdir(parents=True, exist_ok=False)
    assets = output / "pkg"
    shutil.copytree(REPO / "pkg", assets)
    server, _pms = mock_pms.serve(0, media=media, media_next_episode=True)
    port = server.server_address[1]
    runtime = output / "runtime"
    runtime.mkdir()
    evidence = {"cycles": []}
    try:
        for cycle in range(cycles):
            sim = launch_playing(binary, port, runtime, assets, output)
            # Let playback advance past the first frame so the kill lands mid-playback.
            wait(sim, output, r"loop=.*route=player .*pos=[1-9]\d*s", timeout=25)
            before = snapshot_state(runtime)
            started = time.monotonic()
            sim.proc.kill()
            code = sim.proc.wait(10)
            killed_at = time.monotonic()
            sim.close()
            assert code != 0, f"kill -9 did not terminate the simulator (exit {code})"
            evidence["cycles"].append({
                "cycle": cycle, "killed_exit": code,
                "playing_seconds": round(killed_at - started, 2),
                "state_before": before,
            })
            # Restart on the same runtime dir: the next launch must not crash-loop or ask to sign in.
            sim = launch_playing(binary, port, runtime, assets, output)
            assert sim.proc.poll() is None, "simulator exited during relaunch"
            after = snapshot_state(runtime)
            for name, value in before.items():
                assert name in after, f"{name} disappeared across the kill"
                assert after[name][1] > 0, f"{name} is empty after the kill"
            evidence["cycles"][-1]["state_after"] = after
            evidence["cycles"][-1]["relaunch_playing"] = True
            sim.close()
        (output / "soak-kill.json").write_text(json.dumps(evidence, indent=1))
        print(f"PASS {cycles} kill-during-playback cycles relaunched and played; evidence: {output}", flush=True)
    finally:
        server.shutdown()
        server.server_close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sim", type=Path, required=True)
    parser.add_argument("--media", type=Path, required=True)
    parser.add_argument("--out", type=Path, help="new directory for runtime, pkg copy and logs")
    parser.add_argument("--cycles", type=int, default=2, help="kill/relaunch cycles (default 2)")
    args = parser.parse_args()
    if args.out:
        verify(args.sim, args.media, args.out, args.cycles)
        print(f"Evidence: {args.out}")
    else:
        with tempfile.TemporaryDirectory(prefix="plx-soak-kill-") as root:
            verify(args.sim, args.media, Path(root) / "out", args.cycles)


if __name__ == "__main__":
    main()
