#!/usr/bin/env python3
"""Compatibility entry for document-validator pdf."""
from _validator import run

if __name__ == "__main__":
    raise SystemExit(run("pdf"))
