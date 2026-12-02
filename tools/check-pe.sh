#!/usr/bin/env bash
# Verifies the exploit-mitigation flags of the MinGW (fallback) build with objdump.
# The release build is MSVC; check it with tools/check_pe.py, which also checks ASLR, DEP,
# DependentLoadFlags, delay-loaded imports and the signature.
# Usage: tools/check-pe.sh target/x86_64-pc-windows-gnu/release/windows-toolbox.exe
set -euo pipefail
exe="${1:?usage: check-pe.sh <exe>}"
objdump="${OBJDUMP:-x86_64-w64-mingw32-objdump}"
out="$("$objdump" -p "$exe")"
fail=0
need() {
    if grep -q "$1" <<<"$out"; then echo "ok   $2"; else echo "FAIL $2"; fail=1; fi
}
need 'PE32+'                    '64-bit PE'
need 'DYNAMIC_BASE'             'ASLR (DYNAMIC_BASE)'
need 'HIGH_ENTROPY_VA'          'High-entropy 64-bit ASLR'
need 'NX_COMPAT'                'DEP (NX_COMPAT)'
# ASLR only works if the image can be relocated.
if grep -E 'Entry 5 [0-9a-f]+ ([0-9a-f]*[1-9a-f][0-9a-f]*) +Base Relocation' <<<"$out" >/dev/null; then
    echo "ok   base relocations present"
else
    echo "FAIL base relocations missing"; fail=1
fi
if grep -q 'NO_SEH' <<<"$out"; then echo "note NO_SEH set"; fi
if ! grep -q 'GUARD_CF' <<<"$out"; then echo "note Control Flow Guard is not available for MinGW builds (documented residual risk)"; fi
echo "-- imported DLLs (all should be Windows system DLLs):"
grep 'DLL Name' <<<"$out" | sort -u | sed 's/^\s*/   /'
exit $fail
