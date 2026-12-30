"""Windows: python test/e2e/fixtures/newWindowAccelerator.py after npm run build.

Runs the real Electron accelerator on a private, non-input Win32 desktop.
Never switches desktops or sends keys to the user's desktop. Python has no extra dependencies.
"""
import ctypes as native
from ctypes import wintypes as win
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time
import uuid

if sys.platform != "win32":
    raise SystemExit("The private desktop accelerator fixture requires Windows")

import msvcrt

user = native.WinDLL("user32", use_last_error=True)
kernel = native.WinDLL("kernel32", use_last_error=True)
user.CreateDesktopW.argtypes = [win.LPCWSTR, win.LPCWSTR, native.c_void_p, win.DWORD, win.DWORD, native.c_void_p]
user.CreateDesktopW.restype = win.HANDLE
user.OpenInputDesktop.argtypes = [win.DWORD, win.BOOL, win.DWORD]
user.OpenInputDesktop.restype = win.HANDLE
user.GetProcessWindowStation.restype = win.HANDLE
user.CloseDesktop.argtypes = [win.HANDLE]
user.GetUserObjectInformationW.argtypes = [win.HANDLE, native.c_int, native.c_void_p, win.DWORD, native.POINTER(win.DWORD)]
user.GetWindowThreadProcessId.argtypes = [win.HWND, native.POINTER(win.DWORD)]
WindowVisitor = native.WINFUNCTYPE(win.BOOL, win.HWND, win.LPARAM)
user.EnumDesktopWindows.argtypes = [win.HANDLE, WindowVisitor, win.LPARAM]


class StartupInfo(native.Structure):
    _fields_ = [
        ("cb", win.DWORD), ("lpReserved", win.LPWSTR), ("lpDesktop", win.LPWSTR), ("lpTitle", win.LPWSTR),
        ("dwX", win.DWORD), ("dwY", win.DWORD), ("dwXSize", win.DWORD), ("dwYSize", win.DWORD),
        ("dwXCountChars", win.DWORD), ("dwYCountChars", win.DWORD), ("dwFillAttribute", win.DWORD),
        ("dwFlags", win.DWORD), ("wShowWindow", win.WORD), ("cbReserved2", win.WORD),
        ("lpReserved2", native.c_void_p), ("hStdInput", win.HANDLE), ("hStdOutput", win.HANDLE), ("hStdError", win.HANDLE),
    ]


class ProcessInfo(native.Structure):
    _fields_ = [
        ("hProcess", win.HANDLE), ("hThread", win.HANDLE), ("dwProcessId", win.DWORD), ("dwThreadId", win.DWORD),
    ]


kernel.CreateProcessW.argtypes = [
    win.LPCWSTR, win.LPWSTR, native.c_void_p, native.c_void_p, win.BOOL, win.DWORD,
    native.c_void_p, win.LPCWSTR, native.POINTER(StartupInfo), native.POINTER(ProcessInfo),
]
kernel.WaitForSingleObject.argtypes = [win.HANDLE, win.DWORD]
kernel.GetExitCodeProcess.argtypes = [win.HANDLE, native.POINTER(win.DWORD)]
kernel.CloseHandle.argtypes = [win.HANDLE]


def object_name(handle):
    buffer = native.create_unicode_buffer(512)
    size = win.DWORD()
    if not user.GetUserObjectInformationW(handle, 2, buffer, native.sizeof(buffer), native.byref(size)):
        raise native.WinError(native.get_last_error())
    return buffer.value


def input_desktop():
    handle = user.OpenInputDesktop(0, False, 0x41)  # READOBJECTS | ENUMERATE
    if not handle:
        raise native.WinError(native.get_last_error())
    return handle


def window_processes(desktop):
    found = set()

    @WindowVisitor
    def collect(window, _):
        pid = win.DWORD()
        user.GetWindowThreadProcessId(window, native.byref(pid))
        found.add(pid.value)
        return True

    if not user.EnumDesktopWindows(desktop, collect, 0):
        raise native.WinError(native.get_last_error())
    return found


desktop_root = Path(__file__).resolve().parents[3]
private_name = "akra-accelerator-" + uuid.uuid4().hex
output_dir = desktop_root / "test-results" / private_name
output_dir.mkdir(parents=True)
log = output_dir / "output.log"
fixture = Path(__file__).with_suffix(".mjs")
node = shutil.which("node")
if not node:
    raise SystemExit("node is required")

original = input_desktop()
original_name = object_name(original)
# CREATEWINDOW, CREATEMENU, READOBJECTS, WRITEOBJECTS and ENUMERATE only. No SWITCHDESKTOP access.
private = user.CreateDesktopW(private_name, None, None, 0, 0xC7, None)
if not private:
    user.CloseDesktop(original)
    raise native.WinError(native.get_last_error())

process = ProcessInfo()
started = False
observed = False
exit_code = win.DWORD(1)
previous = os.environ.get("AKRA_E2E_PRIVATE_DESKTOP")
try:
    if object_name(private) == original_name:
        raise RuntimeError("The test desktop must not be the input desktop")
    os.environ["AKRA_E2E_PRIVATE_DESKTOP"] = private_name
    with open(log, "wb", buffering=0) as output, open(os.devnull, "rb", buffering=0) as null:
        for file in (output, null):
            os.set_handle_inheritable(msvcrt.get_osfhandle(file.fileno()), True)
        startup = StartupInfo()
        startup.cb = native.sizeof(startup)
        startup.lpDesktop = object_name(user.GetProcessWindowStation()) + chr(92) + private_name
        startup.dwFlags = 0x101  # USESTDHANDLES | USESHOWWINDOW (hide the Node console)
        startup.wShowWindow = 0
        startup.hStdInput = msvcrt.get_osfhandle(null.fileno())
        startup.hStdOutput = startup.hStdError = msvcrt.get_osfhandle(output.fileno())
        command = native.create_unicode_buffer(subprocess.list2cmdline([
            node, "--experimental-strip-types", "--disable-warning=ExperimentalWarning",
            "--disable-warning=MODULE_TYPELESS_PACKAGE_JSON", str(fixture),
        ]))
        if not kernel.CreateProcessW(node, command, None, None, True, 0x08000000, None,
                                     str(desktop_root), native.byref(startup), native.byref(process)):
            raise native.WinError(native.get_last_error())
        started = True
        deadline = time.monotonic() + 120
        while True:
            current = input_desktop()
            try:
                if object_name(current) != original_name:
                    raise RuntimeError("The input desktop changed during the fixture")
            finally:
                user.CloseDesktop(current)
            text = log.read_text(encoding="utf8", errors="replace")
            match = re.search(r"NATIVE_ELECTRON_PID=(\d+)", text)
            if match:
                electron_pid = int(match.group(1))
                if electron_pid in window_processes(original):
                    raise RuntimeError("Test Electron leaked onto the input desktop")
                observed |= electron_pid in window_processes(private)
            if kernel.WaitForSingleObject(process.hProcess, 100) == 0:
                break
            if time.monotonic() > deadline:
                raise TimeoutError("Private desktop fixture exceeded 120 seconds")
        if not kernel.GetExitCodeProcess(process.hProcess, native.byref(exit_code)):
            raise native.WinError(native.get_last_error())
        print(log.read_text(encoding="utf8", errors="replace"))
        print("Report:", log)
        if not observed:
            raise RuntimeError("No Electron window was observed on the private desktop")
        print("PASS private desktop isolation; input desktop unchanged:", original_name)
finally:
    if started and kernel.WaitForSingleObject(process.hProcess, 0) != 0:
        # The retained process handle proves this is still our live child, not a recycled PID.
        subprocess.run(["taskkill", "/PID", str(process.dwProcessId), "/T", "/F"],
                       creationflags=0x08000000, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)
        kernel.WaitForSingleObject(process.hProcess, 5000)
    if process.hThread:
        kernel.CloseHandle(process.hThread)
    if process.hProcess:
        kernel.CloseHandle(process.hProcess)
    user.CloseDesktop(private)
    user.CloseDesktop(original)
    if previous is None:
        os.environ.pop("AKRA_E2E_PRIVATE_DESKTOP", None)
    else:
        os.environ["AKRA_E2E_PRIVATE_DESKTOP"] = previous

sys.exit(exit_code.value)
