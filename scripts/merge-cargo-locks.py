#!/usr/bin/env python3
"""Print one Cargo.lock listing every external package of the given locks.

The result is input for vendoring only (nixpkgs fetchCargoVendor reads each
package's name, version, source and checksum). It lets one offline source
replacement serve the workspace and the separately locked bundled plug-in
that crates/resonara-app/build.rs builds.
"""
import json
from pathlib import Path
import sys
import tomllib


def main(paths):
    packages = {}
    for path in paths:
        for package in tomllib.loads(Path(path).read_text())["package"]:
            if "source" not in package:
                continue  # workspace and path packages are not vendored
            key = package["name"], package["version"], package["source"]
            previous = packages.setdefault(key, package)
            if previous.get("checksum") != package.get("checksum"):
                raise SystemExit(f"conflicting checksums for {key}")
    print("version = 4")
    for (name, version, source), package in sorted(packages.items()):
        print("\n[[package]]")
        print(f"name = {json.dumps(name)}")
        print(f"version = {json.dumps(version)}")
        print(f"source = {json.dumps(source)}")
        if "checksum" in package:
            print(f"checksum = {json.dumps(package['checksum'])}")


if __name__ == "__main__":
    main(sys.argv[1:])
