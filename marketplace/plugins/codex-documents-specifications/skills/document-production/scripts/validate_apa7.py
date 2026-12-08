#!/usr/bin/env python3
"""Compatibility entry for document-validator apa7."""
from _validator import run

if __name__ == "__main__":
    raise SystemExit(run("apa7"))
