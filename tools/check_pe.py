#!/usr/bin/env python3
"""Verify the exploit mitigations and DLL-loading hardening of a built procwell.exe.

Usage: python3 tools/check_pe.py target/x86_64-pc-windows-msvc/release/procwell.exe
Needs the `pefile` module (Debian/Ubuntu: apt install python3-pefile, else pip install pefile).
Exit status is 0 only when every required check passes.

Since v0.8.1, Control Flow Guard and CET shadow-stack compatibility are *not* required:
v0.8.0 crashed on a real Windows 11 PC with FAST_FAIL_GUARD_ICALL_CHECK_FAILURE (0xC0000409)
because an indirect call (OpenGL ICD / GetProcAddress, or a delay-load helper) was not in the
CFG bitmap. Delay-load of non-KnownDLLs was also dropped; DependentLoadFlags = 0x800 still
forces this exe's imports to load from System32.
"""
import sys

import pefile

# HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\KnownDLLs on Windows 10/11 (x64). The loader
# always maps these from \KnownDlls (System32), so they cannot be planted next to the exe.
KNOWN_DLLS = {
    "advapi32.dll", "clbcatq.dll", "combase.dll", "comdlg32.dll", "coml2.dll", "difxapi.dll",
    "gdi32.dll", "gdiplus.dll", "imagehlp.dll", "imm32.dll", "kernel32.dll", "msctf.dll",
    "msvcrt.dll", "normaliz.dll", "nsi.dll", "ole32.dll", "oleaut32.dll", "psapi.dll",
    "rpcrt4.dll", "sechost.dll", "setupapi.dll", "shcore.dll", "shell32.dll", "shlwapi.dll",
    "user32.dll", "wldap32.dll", "ws2_32.dll",
    # Not in the registry list but always mapped before any exe import is resolved.
    "ntdll.dll", "kernelbase.dll",
}

# Required. CFG and CET were required in v0.7.0–v0.8.0 and are recorded as notes only since v0.8.1.
DLLCHAR_REQUIRED = {
    0x0020: "HIGH_ENTROPY_VA (64-bit high-entropy ASLR)",
    0x0040: "DYNAMIC_BASE (ASLR)",
    0x0100: "NX_COMPAT (DEP)",
}
DLLCHAR_NOTE = {
    0x4000: "GUARD_CF (Control Flow Guard) — not required since v0.8.1",
}
GUARD_CF_INSTRUMENTED = 0x00000100
LOAD_LIBRARY_SEARCH_SYSTEM32 = 0x00000800

failures = 0


def check(ok, text):
    global failures
    print(("ok   " if ok else "FAIL ") + text)
    if not ok:
        failures += 1


def main(path):
    pe = pefile.PE(path, fast_load=False)
    oh = pe.OPTIONAL_HEADER
    check(pe.FILE_HEADER.Machine == 0x8664 and oh.Magic == 0x20B, "PE32+ x64 image")
    for bit, name in DLLCHAR_REQUIRED.items():
        check(oh.DllCharacteristics & bit != 0, name)
    for bit, name in DLLCHAR_NOTE.items():
        present = oh.DllCharacteristics & bit != 0
        print(("note " if not present else "note ") + name + (": present" if present else ": absent (expected)"))
    print(f"     DllCharacteristics = 0x{oh.DllCharacteristics:04X}")

    reloc = oh.DATA_DIRECTORY[pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_BASERELOC"]]
    check(reloc.Size > 0, f"base relocations present ({reloc.Size} bytes), so ASLR can relocate the image")

    lc = getattr(pe, "DIRECTORY_ENTRY_LOAD_CONFIG", None)
    check(lc is not None, "load configuration directory present")
    dlf = None
    if lc is not None:
        s = lc.struct
        dlf = getattr(s, "DependentLoadFlags", None)
        check(dlf == LOAD_LIBRARY_SEARCH_SYSTEM32,
              f"DependentLoadFlags = 0x{(dlf or 0):X} (0x800 = LOAD_LIBRARY_SEARCH_SYSTEM32)")
        gf = getattr(s, "GuardFlags", 0)
        if gf & GUARD_CF_INSTRUMENTED:
            print(f"note GuardFlags 0x{gf:X}: CF_INSTRUMENTED is set (not required since v0.8.1)")
        else:
            print(f"note GuardFlags 0x{gf:X}: CFG not instrumented (expected since v0.8.1)")
        cookie = getattr(s, "SecurityCookie", 0)
        check(cookie != 0, "/GS security cookie present")

    cet = False
    for dbg in getattr(pe, "DIRECTORY_ENTRY_DEBUG", []) or []:
        if dbg.struct.Type == 20:  # IMAGE_DEBUG_TYPE_EX_DLLCHARACTERISTICS
            data = pe.get_data(dbg.struct.AddressOfRawData, dbg.struct.SizeOfData)
            cet = bool(int.from_bytes(data[:4], "little") & 0x1)
    print("note CET shadow-stack compatible: " + ("present" if cet else "absent (expected since v0.8.1)"))

    static = sorted({e.dll.decode().lower() for e in getattr(pe, "DIRECTORY_ENTRY_IMPORT", [])})
    delay = sorted({e.dll.decode().lower() for e in getattr(pe, "DIRECTORY_ENTRY_DELAY_IMPORT", []) or []})
    risky = [d for d in static if d not in KNOWN_DLLS and not d.startswith(("api-ms-win-", "ext-ms-win-"))]
    print("-- static imports (resolved by the loader at start-up):")
    for d in static:
        if d in KNOWN_DLLS:
            tag = "KnownDLL"
        elif d.startswith(("api-ms-win-", "ext-ms-win-")):
            tag = "API set (resolved from the API-set schema, no file search)"
        else:
            tag = "not a KnownDLL (loader uses System32 because DependentLoadFlags = 0x800)"
        print(f"     {d:40s} {tag}")
    if delay:
        print("-- delay-loaded imports:")
        for d in delay:
            print(f"     {d}")
    else:
        print("-- delay-loaded imports: none (expected since v0.8.1)")

    # Planting of this exe's own imports is closed by DependentLoadFlags, so non-KnownDLL
    # static imports are accepted only when that flag is set.
    if dlf == LOAD_LIBRARY_SEARCH_SYSTEM32:
        check(True, "static imports that are not KnownDLLs are still resolved from System32"
              + (f" ({', '.join(risky)})" if risky else ""))
    else:
        check(not risky, "every static import is a KnownDLL or an API set"
              + (f" (risky: {', '.join(risky)})" if risky else ""))

    # Silent speak / camera capture was removed in v0.16.2: Media Foundation must not appear as an
    # import (and must not be reintroduced via source — see tools/check_no_camera.py).
    mf = [d for d in static + delay if d in ("mf.dll", "mfplat.dll", "mfreadwrite.dll", "mfsensorgroup.dll")]
    check(not mf, "Media Foundation is not imported (camera feature removed)" + (f" (imported: {', '.join(mf)})" if mf else ""))

    sec = oh.DATA_DIRECTORY[pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_SECURITY"]]
    print(f"note Authenticode signature: {'present (' + str(sec.Size) + ' bytes)' if sec.Size else 'not signed'}")
    res = getattr(pe, "DIRECTORY_ENTRY_RESOURCE", None)
    has_manifest = res is not None and any(e.id == 24 for e in res.entries)
    check(has_manifest, "application manifest embedded (asInvoker, PerMonitorV2)")
    print("all checks passed" if failures == 0 else f"{failures} check(s) failed")
    return 0 if failures == 0 else 1


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1]))
