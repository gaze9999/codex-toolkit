"""Forward the legacy projection-check invocation to the Rust CLI."""
import os
from pathlib import Path
import subprocess
import sys


def main():
    manifest = Path(__file__).resolve().parents[1] / "cli" / "Cargo.toml"
    cache = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache"))
    target = os.environ.get("CARGO_TARGET_DIR", str(cache / "projection-check" / "cargo"))
    command = ["cargo", "run", "--quiet", "--locked", "--release", "--manifest-path",
               str(manifest), "--target-dir", target, "--", *sys.argv[1:]]
    try:
        return subprocess.run(command, check=False).returncode
    except OSError as exc:
        print(f"Projection check failed: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
