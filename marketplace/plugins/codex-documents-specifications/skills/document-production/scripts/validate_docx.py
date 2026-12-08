#!/usr/bin/env python3
"""Compatibility entry for document-validator docx."""
from _validator import run

if __name__ == "__main__":
    raise SystemExit(run("docx"))
