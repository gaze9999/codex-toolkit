"""Forward legacy validation commands to the locked native CLI."""
import os
from pathlib import Path
import subprocess
import sys


def run(subcommand):
    manifest = Path(__file__).resolve().parents[1] / "cli" / "Cargo.toml"
    cache = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")) / "document-validator"
    command = ["cargo", "run", "--quiet", "--locked", "--manifest-path", str(manifest),
               "--target-dir", os.environ.get("CARGO_TARGET_DIR", str(cache)), "--", subcommand]
    try:
        return subprocess.call([*command, *sys.argv[1:]])
    except OSError as exc:
        print(f"Cannot start document-validator: {exc}", file=sys.stderr)
        return 2
