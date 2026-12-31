#!/usr/bin/env python3
"""Build and audit the Resonara Freeverb CLAP plugin."""
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT.parent / "shared"))
import build_plugin

if __name__ == "__main__":
    build_plugin.main(ROOT, "Resonara Freeverb", "org.resonara.freeverb")
