"""Windows: python test/e2e/fixtures/newWindowAccelerator.py after npm run build.

Runs the real Electron accelerator on a private, non-input Win32 desktop.
Never switches desktops or sends keys to the user's desktop. Python has no extra dependencies.
"""
import ctypes as native
from ctypes import wintypes as win
import os
import json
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
user.GetThreadDesktop.argtypes = [win.DWORD]
user.GetThreadDesktop.restype = win.HANDLE
kernel.GetCurrentThreadId.restype = win.DWORD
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
kernel.CreateJobObjectW.argtypes = [native.c_void_p, win.LPCWSTR]
kernel.CreateJobObjectW.restype = win.HANDLE
kernel.SetInformationJobObject.argtypes = [win.HANDLE, native.c_int, native.c_void_p, win.DWORD]
kernel.AssignProcessToJobObject.argtypes = [win.HANDLE, win.HANDLE]
kernel.ResumeThread.argtypes = [win.HANDLE]
kernel.ResumeThread.restype = win.DWORD
kernel.TerminateProcess.argtypes = [win.HANDLE, win.UINT]


class JobLimits(native.Structure):
    _fields_ = [
        ("processTime", native.c_int64), ("jobTime", native.c_int64), ("flags", win.DWORD),
        ("minWorkingSet", native.c_size_t), ("maxWorkingSet", native.c_size_t),
        ("activeProcesses", win.DWORD), ("affinity", native.c_size_t),
        ("priority", win.DWORD), ("scheduling", win.DWORD),
    ]


class ExtendedJobLimits(native.Structure):
    _fields_ = [
        ("basic", JobLimits), ("ioCounters", native.c_uint64 * 6),
        ("processMemory", native.c_size_t), ("jobMemory", native.c_size_t),
        ("peakProcessMemory", native.c_size_t), ("peakJobMemory", native.c_size_t),
    ]


def owned_process_job():
    job = kernel.CreateJobObjectW(None, None)
    if not job:
        raise native.WinError(native.get_last_error())
    limits = ExtendedJobLimits()
    limits.basic.flags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    if not kernel.SetInformationJobObject(job, 9, native.byref(limits), native.sizeof(limits)):
        kernel.CloseHandle(job)
        raise native.WinError(native.get_last_error())
    return job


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

    native.set_last_error(0)
    listed = user.EnumDesktopWindows(desktop, collect, 0)
    error = native.get_last_error()
    # An empty desktop can return zero without an error or a callback.
    if not listed and error:
        raise native.WinError(error)
    return found


# Spawned by the Node fixture before it starts Electron, and again before focus/key input.
# This child inherits Node's desktop. An environment prefix is not evidence of isolation.
if len(sys.argv) == 3 and sys.argv[1] == "--verify-private-desktop":
    expected = sys.argv[2]
    thread_name = object_name(user.GetThreadDesktop(kernel.GetCurrentThreadId()))
    current = input_desktop()
    try:
        input_name = object_name(current)
        if not expected.startswith("akra-accelerator-") or thread_name != expected or thread_name == input_name:
            raise RuntimeError("The fixture is not on its private, non-input desktop")
        print(json.dumps({"desktop": thread_name, "inputDesktop": input_name, "isolated": True}))
    finally:
        user.CloseDesktop(current)
    sys.exit(0)

if len(sys.argv) != 1:
    raise SystemExit("Usage: python newWindowAccelerator.py")

desktop_root = Path(__file__).resolve().parents[3]
private_name = "akra-accelerator-" + uuid.uuid4().hex
output_dir = desktop_root / "test-results" / private_name
output_dir.mkdir(parents=True)
log = output_dir / "output.log"
app_data = output_dir / "app-data"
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
job = None
started = False
assigned = False
observed = False
exit_code = win.DWORD(1)
environment_names = ("AKRA_E2E_PRIVATE_DESKTOP", "AKRA_E2E_DESKTOP_PYTHON", "AKRA_E2E_ACCELERATOR_ROOT")
previous = {key: os.environ.get(key) for key in environment_names}
try:
    if object_name(private) == original_name:
        raise RuntimeError("The test desktop must not be the input desktop")
    app_data.mkdir()
    job = owned_process_job()
    os.environ["AKRA_E2E_PRIVATE_DESKTOP"] = private_name
    os.environ["AKRA_E2E_DESKTOP_PYTHON"] = sys.executable
    os.environ["AKRA_E2E_ACCELERATOR_ROOT"] = str(app_data)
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
        if not kernel.CreateProcessW(node, command, None, None, True, 0x08000004, None,
                                     str(desktop_root), native.byref(startup), native.byref(process)):
            raise native.WinError(native.get_last_error())
        started = True
        # The process starts suspended: no Electron descendant can escape job ownership.
        if not kernel.AssignProcessToJobObject(job, process.hProcess):
            raise native.WinError(native.get_last_error())
        assigned = True
        if kernel.ResumeThread(process.hThread) == 0xFFFFFFFF:
            raise native.WinError(native.get_last_error())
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
    cleanup_error = None
    try:
        # Closing the non-inherited job handle kills descendants even if Node crashed first.
        if job:
            kernel.CloseHandle(job)
        if started:
            if not assigned:
                kernel.TerminateProcess(process.hProcess, 1)  # Still suspended, no descendants.
            if kernel.WaitForSingleObject(process.hProcess, 5000) != 0:
                cleanup_error = "The owned Node process did not exit"
        deadline = time.monotonic() + 5
        while window_processes(private):
            if time.monotonic() > deadline:
                cleanup_error = "Owned windows remain on the private desktop"
                break
            time.sleep(0.05)
        if cleanup_error is None:
            print("PASS owned private-desktop windows released")
            # The runner owns this fresh directory, even when Node exits before its finally.
            if app_data.resolve().parent != output_dir.resolve():
                raise RuntimeError("Refusing to remove app data outside this run")
            deadline = time.monotonic() + 5
            while app_data.exists():
                try:
                    shutil.rmtree(app_data)
                except OSError:
                    if time.monotonic() > deadline:
                        raise
                    time.sleep(0.05)
            print("PASS owned app data released")
    finally:
        if process.hThread:
            kernel.CloseHandle(process.hThread)
        if process.hProcess:
            kernel.CloseHandle(process.hProcess)
        user.CloseDesktop(private)
        user.CloseDesktop(original)
        for key, value in previous.items():
            if value is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = value
    if cleanup_error:
        raise RuntimeError(cleanup_error)

sys.exit(exit_code.value)
