#!/usr/bin/env python3
"""Distribute canonical app JSON wire contracts to consumer checkouts.

Canonical sources live in contracts/app/. Each consumer receives byte-identical
copies at its existing contract paths plus the canonical sources, this
generator and a receipt binding per-contract and generator SHA-256 digests.
--check works offline in each consumer with Python 3 only. Copies in consumers
are generated distribution artifacts; never maintain them there.
"""

import argparse
import hashlib
import json
import pathlib
import sys

SCRIPT = pathlib.Path(__file__).resolve()
ROOT = SCRIPT.parent.parent
APP_DIR = ROOT / "contracts/app"
RECEIPT = ROOT / "contracts/app-source.json"

# Consumer target -> repository directory name resolved beside this checkout.
TARGETS = {
    "foss": "ottplay-foss",
    "control": "ottplay-control-server",
    "lg": "ottplay-lg",
}

# Canonical contract file -> consumer target -> checkout-relative output paths.
# Only contracts duplicated across repositories (or explicitly shared app
# contracts) are listed; consumer-specific contracts stay in their repo.
DISTRIBUTION = {
    "favorites-v1.json": {
        "foss": ["contracts/favorites-v1.json"],
        "control": ["contracts/favorites-v1.json"],
    },
    "local-media-v1.json": {
        "foss": ["contracts/local-media-v1.json"],
        "control": ["contracts/local-media-v1.json"],
        "lg": ["rust-modules/src/app/fixtures/local-media-v1.json"],
    },
    "local-media-session-v1.json": {
        "foss": ["contracts/local-media-session-v1.json"],
        "control": ["contracts/local-media-session-v1.json"],
        "lg": ["rust-modules/src/app/fixtures/local-media-session-v1.json"],
    },
    "plex-queue-v1.json": {
        "foss": ["contracts/plex-queue-v1.json"],
        "control": ["contracts/plex-queue-v1.json"],
        "lg": ["rust-modules/src/app/fixtures/plex-queue-v1.json"],
    },
    "plex-library-v1.json": {
        "control": ["contracts/plex-library-v1.json"],
        "lg": ["rust-modules/src/app/fixtures/plex-library-v1.json"],
    },
    "plex-queue-state-v2.json": {
        "control": ["contracts/plex-queue-state-v2.json"],
        "lg": ["rust-modules/src/app/fixtures/plex-queue-state-v2.json"],
    },
    "multiview-v1.json": {
        "control": ["contracts/multiview-v1.json"],
        "lg": ["contracts/multiview-v1.json"],
    },
    "native-provider-settings-v1.json": {
        "control": ["contracts/native-provider-settings-v1.json"],
        "lg": ["contracts/native-provider-settings-v1.json"],
    },
    "ottplay-embed-v1.json": {
        "foss": ["contracts/ottplay-embed-v1.json"],
    },
}


def safe_relative(path):
    pure = pathlib.PurePosixPath(path)
    return not pure.is_absolute() and ".." not in pure.parts


def load_contracts():
    """Load canonical contract bytes present in this checkout.

    The canonical checkout holds every mapped contract; a consumer checkout
    holds only the subset its receipt lists. Every present file must be a
    valid JSON document with a consumer mapping.
    """
    contracts = {}
    for path in sorted(APP_DIR.glob("*.json")):
        raw = path.read_bytes()
        json.loads(raw)  # canonical sources must remain valid JSON
        if path.name not in DISTRIBUTION:
            sys.exit(f"Contract {path.name} has no consumer mapping")
        contracts[path.name] = raw
    if not contracts:
        sys.exit(f"No app contracts found in {APP_DIR}")
    for name, targets in DISTRIBUTION.items():
        for target, relpaths in targets.items():
            if target not in TARGETS:
                sys.exit(f"Unknown consumer target {target} for {name}")
            for rel in relpaths:
                if not safe_relative(rel):
                    sys.exit(f"Unsafe output path {rel} for {name}")
    return contracts


def contract_names(target):
    return sorted(name for name, targets in DISTRIBUTION.items() if target in targets)


def digests(contracts, names):
    return {
        name: hashlib.sha256(contracts[name]).hexdigest()
        for name in names
        if name in contracts
    }


def make_receipt(contracts, target, generator_digest):
    names = contract_names(target)
    return {
        "version": 1,
        "target": target,
        "contracts": digests(contracts, names),
        "generatorSha256": generator_digest,
    }


def verify_receipt(local, contracts, generator_digest):
    """Bind distributed canonical bytes to this generator and target."""
    if not isinstance(local, dict) or local.get("version") != 1:
        return False
    target = local.get("target")
    if target not in TARGETS:
        return False
    names = local.get("contracts")
    if not isinstance(names, dict):
        return False
    expected = digests(contracts, names)
    if set(expected) != set(names) or expected != names:
        return False
    return local.get("generatorSha256") == generator_digest and local == make_receipt(
        contracts, target, generator_digest
    )


def outputs(target, contracts):
    """Checkout-relative generated files for one consumer target."""
    files = {}
    for name in contract_names(target):
        if name not in contracts:
            continue
        for rel in DISTRIBUTION[name][target]:
            files[rel] = contracts[name]
        files[f"contracts/app/{name}"] = contracts[name]
    return files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--target", choices=sorted(TARGETS))
    args = parser.parse_args()
    contracts = load_contracts()
    generator_digest = hashlib.sha256(SCRIPT.read_bytes()).hexdigest()
    local_receipt = json.loads(RECEIPT.read_text()) if RECEIPT.exists() else None
    if local_receipt is not None and not verify_receipt(
        local_receipt, contracts, generator_digest
    ):
        sys.exit(
            "App contract source receipt differs: redistribute from canonical source"
        )
    if local_receipt is None:
        missing = sorted(set(DISTRIBUTION) - set(contracts))
        if missing:
            sys.exit("Canonical app contracts missing: " + ", ".join(missing))
    if (
        local_receipt is not None
        and args.target
        and args.target != local_receipt["target"]
    ):
        sys.exit(
            f"--target {args.target} does not match this checkout's "
            f"app contract target {local_receipt['target']!r}"
        )
    selected = args.target or (local_receipt["target"] if local_receipt else None)
    if selected:
        targets = [(selected, ROOT)]
    else:
        # Canonical checkout: distribute to sibling consumer checkouts.
        targets = [
            (target, ROOT.parent / TARGETS[target]) for target in sorted(TARGETS)
        ]
    bad = []
    for target, base in targets:
        files = dict(outputs(target, contracts))
        if not selected:
            files["scripts/generate-app-contracts.py"] = SCRIPT.read_bytes()
            files["contracts/app-source.json"] = (
                json.dumps(make_receipt(contracts, target, generator_digest), indent=2)
                + "\n"
            ).encode()
        for rel, value in files.items():
            dest = base / rel
            if args.check:
                if not dest.is_file() or dest.read_bytes() != value:
                    bad.append(str(dest))
            else:
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(value)
    if bad:
        sys.exit("Generated app contracts differ:\n" + "\n".join(bad))
    print(
        ("Checked" if args.check else "Generated")
        + f" app contracts ({', '.join(t for t, _ in targets)})"
    )


if __name__ == "__main__":
    main()
