"""Lists the DLLs a Windows program loads at start (its import table), and flags the ones that
are not part of Windows. Used to check that Toolshed starts on a PC with nothing else installed.

    python support/pe-imports.py target/release/Toolshed.exe [more.exe ...]

Exit status 1 if any program needs a DLL that Windows does not ship.
"""
import struct
import sys

# Part of every Windows 10/11 install. API sets (api-ms-win-*, ext-ms-*) resolve inside Windows.
WINDOWS = {
    "advapi32", "bcrypt", "bcryptprimitives", "cfgmgr32", "combase", "comctl32", "comdlg32", "crypt32", "cryptnet",
    "d2d1", "d3d11", "d3d12", "dbghelp", "dcomp", "dwmapi", "dwrite", "dxgi", "gdi32", "gdiplus", "imm32", "iphlpapi",
    "kernel32", "kernelbase", "mf", "mfplat", "mfreadwrite", "mpr", "msimg32", "msvcrt", "ncrypt", "netapi32", "ntdll",
    "ole32", "oleacc", "oleaut32", "opengl32", "pdh", "powrprof", "propsys", "psapi", "rpcrt4", "rstrtmgr", "secur32",
    "setupapi", "shcore", "shell32", "shlwapi", "sspicli", "ucrtbase", "uiautomationcore", "user32", "userenv",
    "uxtheme", "version", "wininet", "winhttp", "winmm", "winspool.drv", "wintrust", "wldap32", "ws2_32", "wtsapi32",
    "dnsapi", "elscore", "avrt", "mmdevapi", "wlanapi", "bluetoothapis", "hid", "dxva2", "wer", "ktmw32", "authz", "netutils",
    "msi", "cabinet", "imagehlp", "esent", "winusb", "dsound", "xinput1_4", "mfuuid", "windowscodecs", "webservices",
}


def imports(path):
    data = open(path, "rb").read()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    assert data[pe:pe + 4] == b"PE\0\0", f"{path} is not a Windows program"
    sections = struct.unpack_from("<H", data, pe + 6)[0]
    optional = pe + 24
    plus = struct.unpack_from("<H", data, optional)[0] == 0x20B
    directories = optional + (112 if plus else 96)
    table = optional + struct.unpack_from("<H", data, pe + 20)[0]
    ranges = []
    for i in range(sections):
        _, size, address, _, raw = struct.unpack_from("<8sIIII", data, table + 40 * i)
        ranges.append((address, size, raw))

    def offset(rva):
        for address, size, raw in ranges:
            if address <= rva < address + max(size, 1):
                return rva - address + raw
        raise ValueError(hex(rva))

    def names(directory, step, name_at):
        rva = struct.unpack_from("<I", data, directories + 8 * directory)[0]
        found = []
        if not rva:
            return found
        at = offset(rva)
        while True:
            name = struct.unpack_from("<I", data, at + name_at)[0]
            if not name:
                return found
            start = offset(name)
            found.append(data[start:data.index(b"\0", start)].decode("ascii"))
            at += step

    # Directory 1 is the import table; 13 the delay-load table (loaded on first use).
    return names(1, 20, 12), names(13, 32, 4)


def is_windows(dll):
    name = dll.lower()
    stem = name[:-4] if name.endswith(".dll") else name
    return stem.startswith(("api-ms-win-", "ext-ms-")) or stem in WINDOWS or name in WINDOWS


def main(paths):
    bad = False
    for path in paths:
        now, later = imports(path)
        print(path)
        for dll in sorted(now, key=str.lower):
            flag = "" if is_windows(dll) else "   <-- not part of Windows"
            bad |= bool(flag)
            print(f"  {dll}{flag}")
        for dll in sorted(later, key=str.lower):
            flag = "" if is_windows(dll) else "   <-- not part of Windows"
            bad |= bool(flag)
            print(f"  {dll} (on first use){flag}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
