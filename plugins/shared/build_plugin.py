"""Build and audit a bundled CLAP plugin. Each plugin's build.py names itself."""
import argparse
import hashlib
import json
import os
import plistlib
from pathlib import Path
import re
import shutil
import struct
import subprocess

SHARED = Path(__file__).resolve().parent


def validate_native_dynamic_flags(data):
    """Match scarlet-loader-core's admitted DT_FLAGS/DT_FLAGS_1 masks."""
    phoff = struct.unpack_from("<Q", data, 32)[0]
    phsize, phnum = struct.unpack_from("<HH", data, 54)
    if phsize != 56 or phoff + phnum * phsize > len(data):
        raise RuntimeError("invalid program headers")
    for index in range(phnum):
        kind, _, offset, _, _, size, _, _ = struct.unpack_from("<IIQQQQQQ", data, phoff + index * phsize)
        if kind != 2:
            continue
        if offset + size > len(data) or size % 16:
            raise RuntimeError("invalid dynamic table")
        for cursor in range(offset, offset + size, 16):
            tag, value = struct.unpack_from("<qQ", data, cursor)
            if tag == 0:
                break
            if tag == 30 and value & ~8:
                raise RuntimeError("Scarlet rejects DT_FLAGS other than BIND_NOW")
            if tag == 0x6ffffffb and value & ~(1 | 8 | 0x08000000):
                raise RuntimeError("Scarlet rejects DT_FLAGS_1 mode")


def audit(path, machine):
    """Admit only what scarlet-ld loads on dlopen of a native DSO.

    The Scarlet build links Scarlet's std statically into the plugin. That std
    keeps thread-locals in the runtime's native TLS slots, not ELF TLS, so the
    image still has no PT_TLS (rejected for loaded DSOs), no DT_NEEDED and no
    imports. Its one constructor (outline-atomics setup) is a DT_INIT_ARRAY
    entry, which the loader runs before dlopen returns; DT_PREINIT_ARRAY is
    rejected by the loader and is not admitted here either.
    """
    data = path.read_bytes()
    if len(data) < 64 or data[:7] != b"\x7fELF\x02\x01\x01" or struct.unpack_from("<HH", data, 16) != (3, machine):
        raise RuntimeError("expected a little-endian ELF64 ET_DYN for the selected architecture")
    native = machine in (183, 243)
    if native:
        if data[7] != 83:
            raise RuntimeError("expected native Scarlet ELF OSABI (the Scarlet compiler marks its output)")
        validate_native_dynamic_flags(data)
    readelf = shutil.which("readelf") or shutil.which("llvm-readelf") or "readelf"
    dynamic = subprocess.check_output([readelf, "-Wd", str(path)], text=True)
    symbols = subprocess.check_output([readelf, "-W", "--dyn-syms", str(path)], text=True)
    program = subprocess.check_output([readelf, "-Wl", str(path)], text=True)
    relocations = subprocess.check_output([readelf, "-Wr", str(path)], text=True)
    forbidden = ("NEEDED", "RPATH", "RUNPATH", "VERNEED", "VERSYM", "VERDEF", "TEXTREL",
                 "SYMBOLIC", "PREINIT_ARRAY", "RELR", "RELRSZ", "RELRENT")
    if any(f"({tag})" in dynamic for tag in forbidden):
        raise RuntimeError("unsupported dynamic tag:\n" + dynamic)
    if re.search(r"\b(?:TLS|INTERP)\b", program) or re.search(r"\b(?:TLS|IFUNC)\b", symbols):
        raise RuntimeError("TLS/IFUNC/interpreter are forbidden in a CLAP DSO")
    exported = set()
    for line in symbols.splitlines():
        fields = line.split()
        if len(fields) >= 8 and fields[6] == "UND":
            raise RuntimeError("undefined import: " + line)
        if len(fields) >= 8 and fields[4] in ("GLOBAL", "WEAK") and fields[5] == "DEFAULT":
            exported.add(fields[7])
    if not re.search(r"\bOBJECT\b.*\bclap_entry$", symbols, re.M):
        raise RuntimeError("clap_entry is not an exported data symbol")
    if native and exported != {"clap_entry"}:
        # dlopen is RTLD_GLOBAL; anything else exported, such as the embedded
        # std's startup entry points, would join the process-wide scope.
        raise RuntimeError("only clap_entry may be exported, got " + str(sorted(exported)))
    # No imports, so every dynamic relocation must be a local absolute/relative one.
    allowed = {
        62: {"R_X86_64_RELATIVE", "R_X86_64_64", "R_X86_64_GLOB_DAT"},
        183: {"R_AARCH64_RELATIVE", "R_AARCH64_ABS64", "R_AARCH64_GLOB_DAT"},
        243: {"R_RISCV_RELATIVE", "R_RISCV_64"},
    }[machine]
    kinds = set(re.findall(r"\bR_[A-Z0-9_]+\b", relocations))
    if not kinds.issubset(allowed):
        raise RuntimeError("unsupported relocations: " + str(sorted(kinds - allowed)))
    constructors = [tag for tag in ("INIT", "INIT_ARRAY") if f"({tag})" in dynamic]
    return {"machine": machine, "undefined_imports": [], "needed_libraries": [],
            "tls": False, "exports": sorted(exported), "constructors": constructors,
            "relocation_types": sorted(kinds), "size_bytes": len(data),
            "sha256": hashlib.sha256(data).hexdigest()}


def notices(root):
    """The licenses of the plugin and of everything it includes."""
    files = [root / "LICENSE", *sorted((root / "vendor").rglob("LICENSE*")),
             *sorted((SHARED / "clap-sys").glob("LICENSE*"))]
    return "\n".join(f"=== {path.relative_to(SHARED.parent)} ===\n\n{path.read_text()}" for path in files)


def build_macos(command, env, output, root, title, identifier):
    plugin_name = root.name
    crate_name = plugin_name.replace("-", "_")
    # CLAP's macOS discovery uses a .clap bundle; Resonara also loads its raw
    # Mach-O sidecar when bundled beside the executable.
    host = subprocess.check_output([env["RUSTC"], "-vV"], text=True)
    target = re.search(r"^host: (.+)$", host, re.M).group(1)
    if not target.endswith("apple-darwin"):
        raise RuntimeError("--arch macos requires a macOS host toolchain")
    subprocess.run(command, env=env, check=True)
    artifact = output / f"cargo/release/lib{crate_name}.dylib"
    dependencies = subprocess.check_output(["otool", "-L", str(artifact)], text=True)
    libraries = [line.strip().split(" (")[0] for line in dependencies.splitlines()[2:] if line.strip()]
    symbols = subprocess.check_output(["nm", "-gU", str(artifact)], text=True)
    if not re.search(r"\b[SD] _clap_entry$", symbols, re.M):
        raise RuntimeError("clap_entry must be exported data")
    bundle = output / f"{plugin_name}.clap"
    binary = bundle / f"Contents/MacOS/{plugin_name}"
    binary.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(artifact, binary)
    binary.chmod(0o755)
    # Nix's Darwin libiconv is Apple's ABI, but its store install name is not
    # portable. Bind to the OS copy and audit the actual distributable binary.
    for library in libraries:
        if library.startswith("/nix/store/") and library.endswith("/libiconv.2.dylib"):
            subprocess.run(["install_name_tool", "-change", library,
                            "/usr/lib/libiconv.2.dylib", str(binary)], check=True)
    dependencies = subprocess.check_output(["otool", "-L", str(binary)], text=True)
    libraries = [line.strip().split(" (")[0] for line in dependencies.splitlines()[2:] if line.strip()]
    if any(not (p.startswith("/System/Library/Frameworks/") or p in ("/usr/lib/libSystem.B.dylib", "/usr/lib/libobjc.A.dylib", "/usr/lib/libiconv.2.dylib")) for p in libraries):
        raise RuntimeError("unexpected macOS dependencies: " + str(libraries))
    version = re.search(r'^version = "([^"]+)"', (root / "Cargo.toml").read_text(), re.M).group(1)
    info = dict(CFBundleExecutable=plugin_name, CFBundleIdentifier=identifier,
                CFBundleName=title, CFBundlePackageType="BNDL",
                CFBundleShortVersionString=version, CFBundleVersion=version)
    (bundle / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
    subprocess.run(["codesign", "--force", "--sign", "-", str(bundle)], check=True)
    subprocess.run(["codesign", "--verify", "--strict", str(bundle)], check=True)
    license_path = output / f"{plugin_name}.LICENSE.txt"
    license_path.write_text(notices(root))
    report = dict(artifact=str(bundle), original_target=target, needed_libraries=libraries,
                  sha256=hashlib.sha256(binary.read_bytes()).hexdigest(), size_bytes=binary.stat().st_size,
                  license_notices=str(license_path), build_command=command, rustc=host.strip(),
                  runtime_validation="Mach-O audited; execute through a CLAP host to validate runtime",
                  signature="ad-hoc; not notarized")
    (output / "build.json").write_text(json.dumps(report, indent=2) + "\n")
    print(bundle)


def main(root, title, identifier):
    parser = argparse.ArgumentParser(description=f"Build and audit the {title} CLAP plugin.")
    parser.add_argument("--arch", choices=("macos", "linux", "aarch64", "riscv64"), required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--toolchain", type=Path, help="toolchain prefix containing bin/{rustc,cargo,rustdoc}")
    parser.add_argument("--offline", action="store_true")
    args = parser.parse_args()
    plugin_name = root.name
    crate_name = plugin_name.replace("-", "_")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    if args.toolchain:
        tool_bin = args.toolchain.resolve() / "bin"
        rustc, cargo, rustdoc = (str(tool_bin / name) for name in ("rustc", "cargo", "rustdoc"))
    else:
        rustc, cargo, rustdoc = (shutil.which(name) for name in ("rustc", "cargo", "rustdoc"))
        if not all((rustc, cargo, rustdoc)):
            parser.error("missing Rust tools; supply --toolchain or set PATH")
        tool_bin = Path(rustc).parent
    env = os.environ.copy()
    env.update(RUSTC=rustc, RUSTDOC=rustdoc, CARGO_TARGET_DIR=str(output / "cargo"))
    env["PATH"] = str(tool_bin) + os.pathsep + env.get("PATH", "")
    command = [cargo, "build", "--release", "--locked", "--manifest-path", str(root / "Cargo.toml")]
    if args.arch == "macos":
        if args.offline:
            command.append("--offline")
        build_macos(command, env, output, root, title, identifier)
        return
    original = "host Linux"
    if args.arch == "linux":
        machine = 62
        artifact = output / f"cargo/release/lib{crate_name}.so"
        destination = output / f"{plugin_name}.clap"
    else:
        machine = 183 if args.arch == "aarch64" else 243
        original = "aarch64-unknown-scarlet" if args.arch == "aarch64" else "riscv64gc-unknown-scarlet"
        # The installed target and its std link the cdylib; build.rs adds the
        # loader's link policy (eager binding, clap_entry-only exports).
        command += ["--target", original]
        artifact = output / "cargo" / original / f"release/lib{crate_name}.so"
        destination = output / f"staging/usr/lib/clap/{plugin_name}.clap"
    if args.offline:
        command.append("--offline")
    subprocess.run(command, env=env, check=True)
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(artifact, destination)
    report = audit(destination, machine)
    license_path = destination.with_name(f"{plugin_name}.LICENSE.txt")
    license_path.write_text(notices(root))
    report["license_notices"] = str(license_path)
    report.update(artifact=str(destination), original_target=original, build_command=command,
                  rustc=subprocess.check_output([rustc, "--version", "--verbose"], text=True).strip(),
                  runtime_validation="ELF audited; execute through a CLAP host to validate runtime")
    (output / "build.json").write_text(json.dumps(report, indent=2) + "\n")
    print(destination)

