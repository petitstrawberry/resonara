"""Regression for Scarlet's loader admission audit, independent of host readelf."""
import importlib.util
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch
spec = importlib.util.spec_from_file_location("builder", Path(__file__).with_name("build_plugin.py"))
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)

class DynamicFlags(unittest.TestCase):
    def image(self, tag, value):
        data = bytearray(152)
        struct.pack_into("<Q", data, 32, 64)
        struct.pack_into("<HH", data, 54, 56, 1)
        struct.pack_into("<IIQQQQQQ", data, 64, 2, 0, 120, 0, 0, 32, 32, 8)
        struct.pack_into("<qQ", data, 120, tag, value)
        return data
    def test_symbolic_was_buildable_but_cannot_be_loaded(self):
        with self.assertRaisesRegex(RuntimeError, "BIND_NOW"):
            builder.validate_native_dynamic_flags(self.image(30, 2 | 8))
    def test_eager_binding_and_loader_supported_modes(self):
        for tag, value in [(30, 8), (30, 0), (0x6ffffffb, 1 | 8 | 0x08000000)]:
            builder.validate_native_dynamic_flags(self.image(tag, value))
    def test_unknown_modes_and_truncated_headers_rejected(self):
        with self.assertRaises(RuntimeError):
            builder.validate_native_dynamic_flags(self.image(0x6ffffffb, 0x10))
        with self.assertRaises(RuntimeError):
            builder.validate_native_dynamic_flags(self.image(30, 8)[:110])

DYNAMIC = """\
  0x000000000000000e (SONAME)       Library soname: [resonara-freeverb.clap]
  0x000000000000001e (FLAGS)        BIND_NOW
  0x000000006ffffffb (FLAGS_1)      NOW
  0x0000000000000019 (INIT_ARRAY)   0x3cf2e8
"""
SYMBOLS = """\
   Num:    Value          Size Type    Bind   Vis       Ndx Name
     0: 0000000000000000     0 NOTYPE  LOCAL  DEFAULT   UND
     1: 00000000003afa50    40 OBJECT  GLOBAL DEFAULT    10 clap_entry
"""
PROGRAM = "  LOAD 0x000000 0x0 0x0 0x0e36cc 0x0e36cc R 0x1000\n"
RELOCATIONS = "00000000003d1a58  0000000000000403 R_AARCH64_RELATIVE 387ab8\n"


class Audit(unittest.TestCase):
    """The std-linked Scarlet object: one constructor, no imports, one export."""
    def audit(self, dynamic=DYNAMIC, symbols=SYMBOLS, program=PROGRAM):
        data = DynamicFlags.image(None, 30, 8)
        data[:8] = b"\x7fELF\x02\x01\x01\x53"
        struct.pack_into("<HH", data, 16, 3, 183)
        outputs = {"-Wd": dynamic, "--dyn-syms": symbols, "-Wl": program, "-Wr": RELOCATIONS}
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "resonara-freeverb.clap"
            path.write_bytes(data)
            with patch.object(builder.subprocess, "check_output",
                              lambda command, text: outputs[command[-2]]):
                return builder.audit(path, 183)
    def test_std_object_with_constructor_is_admitted(self):
        report = self.audit()
        self.assertEqual(report["exports"], ["clap_entry"])
        self.assertEqual(report["constructors"], ["INIT_ARRAY"])
    def test_exported_runtime_symbols_rejected(self):
        extra = SYMBOLS + "     2: 000000000038cad0  4544 FUNC    GLOBAL DEFAULT     9 __scarlet_start\n"
        with self.assertRaisesRegex(RuntimeError, "only clap_entry"):
            self.audit(symbols=extra)
    def test_imports_needed_preinit_and_tls_rejected(self):
        imported = SYMBOLS + "     2: 0000000000000000     0 FUNC    GLOBAL DEFAULT   UND dlsym\n"
        for kwargs in [dict(symbols=imported),
                       dict(dynamic=DYNAMIC + " 0x1 (NEEDED) Shared library: [libstd.so]\n"),
                       dict(dynamic=DYNAMIC + " 0x20 (PREINIT_ARRAY) 0x1000\n"),
                       dict(program=PROGRAM + "  TLS 0x0 0x0 0x0 0x8 0x8 R 0x8\n")]:
            with self.assertRaises(RuntimeError):
                self.audit(**kwargs)

if __name__ == "__main__":
    unittest.main()
