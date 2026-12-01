"""Exercise terminal-preview.exe in an isolated Windows ConPTY (stdlib only)."""
import argparse
import ctypes as c
from ctypes import wintypes as w
import os
from pathlib import Path
from statistics import median
from threading import Thread
import time
import msvcrt

k = c.WinDLL("kernel32", use_last_error=True)
p = c.WinDLL("psapi", use_last_error=True)
handle = w.HANDLE
pointer = c.c_void_p


def api(dll, name, result, *args):
    call = getattr(dll, name)
    call.restype = result
    call.argtypes = args
    return call


class Coord(c.Structure):
    _fields_ = [("x", c.c_short), ("y", c.c_short)]


class Startup(c.Structure):
    _fields_ = [("cb", w.DWORD), ("reserved", w.LPWSTR), ("desktop", w.LPWSTR),
                ("title", w.LPWSTR)] + [(field, w.DWORD) for field in
                ("x", "y", "w", "h", "cols", "rows", "fill", "flags")] + [
                ("show", w.WORD), ("reserved_size", w.WORD), ("data", pointer),
                ("stdin", handle), ("stdout", handle), ("stderr", handle), ("attributes", pointer)]


class Process(c.Structure):
    _fields_ = [("process", handle), ("thread", handle), ("pid", w.DWORD), ("tid", w.DWORD)]


class Memory(c.Structure):
    _fields_ = [("cb", w.DWORD), ("faults", w.DWORD)] + [(field, c.c_size_t) for field in
                ("peak", "working", "peak_paged", "paged", "peak_nonpaged", "nonpaged", "pagefile", "peak_pagefile")]


create_pipe = api(k, "CreatePipe", w.BOOL, c.POINTER(handle), c.POINTER(handle), pointer, w.DWORD)
close = api(k, "CloseHandle", w.BOOL, handle)
create_pty = api(k, "CreatePseudoConsole", c.c_long, Coord, handle, handle, w.DWORD, c.POINTER(handle))
resize_pty = api(k, "ResizePseudoConsole", c.c_long, handle, Coord)
close_pty = api(k, "ClosePseudoConsole", None, handle)
init = api(k, "InitializeProcThreadAttributeList", w.BOOL, pointer, w.DWORD, w.DWORD, c.POINTER(c.c_size_t))
update = api(k, "UpdateProcThreadAttribute", w.BOOL, pointer, w.DWORD, c.c_size_t, pointer, c.c_size_t, pointer, pointer)
delete = api(k, "DeleteProcThreadAttributeList", None, pointer)
create = api(k, "CreateProcessW", w.BOOL, w.LPCWSTR, w.LPWSTR, pointer, pointer, w.BOOL,
             w.DWORD, pointer, w.LPCWSTR, c.POINTER(Startup), c.POINTER(Process))
wait = api(k, "WaitForSingleObject", w.DWORD, handle, w.DWORD)
terminate = api(k, "TerminateProcess", w.BOOL, handle, w.UINT)
exit_code = api(k, "GetExitCodeProcess", w.BOOL, handle, c.POINTER(w.DWORD))
get_std = api(k, "GetStdHandle", handle, w.DWORD)
set_std = api(k, "SetStdHandle", w.BOOL, w.DWORD, handle)
times = api(k, "GetProcessTimes", w.BOOL, handle, *(c.POINTER(w.FILETIME),) * 4)
memory = api(p, "GetProcessMemoryInfo", w.BOOL, handle, c.POINTER(Memory), w.DWORD)


def require(ok):
    if not ok:
        raise c.WinError(c.get_last_error())


def pipe():
    read, write = handle(), handle()
    require(create_pipe(c.byref(read), c.byref(write), None, 0))
    return read, write


def cpu_seconds(process):
    values = [w.FILETIME() for _ in range(4)]
    require(times(process, *(c.byref(value) for value in values)))
    return sum((value.dwHighDateTime << 32) | value.dwLowDateTime for value in values[2:]) / 1e7


def send_keys(keyboard, keys):
    # ConPTY requests Win32 input mode. Supply the same key records as Windows Terminal.
    for key in keys:
        vk = 0xBF if key in "/?" else ord(key.upper())
        modifiers = 16 if key == "?" else 0
        for down in (1, 0):
            keyboard.write(f"\x1b[{vk};0;{ord(key)};{down};{modifiers};1_".encode("ascii"))


def saw(transcript, start, token, seconds):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if transcript.find(token, start) != -1:
            return True
        time.sleep(0.002)
    return False


def check_gallery(console, keyboard, transcript, process):
    assert saw(transcript, 0, b"Quattro VPN (590)", 5), "590-profile group missing"
    assert resize_pty(console, Coord(120, 40)) == 0
    assert saw(transcript, 0, "Танзания".encode(), 5), "country sample missing"
    has_images = saw(transcript, 0, b"\x1bP0;1q", 0.3)
    if not has_images:
        assert saw(transcript, 0, b"IMAGE/ISO", 3), "ISO fallback missing"
    start = len(transcript)
    send_keys(keyboard, "g")
    # A differential frame can retain the leading I from IMAGE.
    assert saw(transcript, start, b"SO ", 3), "ISO style missing"
    start = len(transcript)
    send_keys(keyboard, "g")
    assert saw(transcript, start, b"MAGE", 3), "image preference missing"
    if has_images:
        assert saw(transcript, start, b"\x1bP0;1q", 3), "images did not reappear"
    for _ in range(7):
        start = len(transcript)
        send_keys(keyboard, "t")
        assert saw(transcript, start, b"Quattro VPN", 3), "theme did not redraw profiles"
    start = len(transcript)
    send_keys(keyboard, "l")
    assert resize_pty(console, Coord(121, 40)) == 0
    assert saw(transcript, start, "Профили".encode(), 5), "Russian page title missing after resize"
    for width, height in ((40, 15), (60, 20), (160, 40), (80, 24), (240, 60), (120, 40)):
        assert resize_pty(console, Coord(width, height)) == 0
        time.sleep(0.10)
    start, at = len(transcript), time.perf_counter()
    keyboard.write(b"\x1b[35;79;0;1;256;1_\x1b[35;79;0;0;256;1_")  # End
    assert saw(transcript, start, b"038 ", 3), "scroll did not reach the last profile"
    print(f"629-profile gallery reached its final row in {(time.perf_counter() - at) * 1000:.1f} ms")
    working = Memory(cb=c.sizeof(Memory))
    require(memory(process, c.byref(working), working.cb))
    print(f"Gallery preview working set: {working.working / (1024 ** 2):.1f} MiB")


def run_main(exe, idle_redraw, gallery=False, full_preview=False):
    child_input, input_pipe = pipe()
    output_pipe, child_output = pipe()
    console = handle()
    proc = Process()
    if create_pty(Coord(80, 24), child_input, child_output, 0, c.byref(console)) != 0:
        raise RuntimeError("CreatePseudoConsole failed")
    close(child_input)
    close(child_output)
    transcript = bytearray()
    output = os.fdopen(msvcrt.open_osfhandle(output_pipe.value, os.O_BINARY), "rb")

    def drain():
        with output:
            while chunk := output.read1(65536):
                transcript.extend(chunk)

    reader = Thread(target=drain, daemon=True)
    reader.start()
    try:
        size = c.c_size_t()
        init(None, 1, 0, c.byref(size))
        attributes = c.create_string_buffer(size.value)
        require(init(attributes, 1, 0, c.byref(size)))
        try:
            require(update(attributes, 0, 0x00020016, console, c.sizeof(handle), None, None))
            startup = Startup(cb=c.sizeof(Startup), attributes=c.cast(attributes, pointer))
            args = c.create_unicode_buffer(f'"{exe}"' + (" --idle-redraw" if idle_redraw else ""))
            if gallery:
                args = c.create_unicode_buffer(args.value + " --flag-gallery")
            if full_preview:
                args = c.create_unicode_buffer(args.value + " --full-preview")
            # A runner with redirected stdio can leak those standard handles
            # into CreateProcess even though the child belongs to our ConPTY.
            # Clear only this script's handle slots while creating the child.
            standard = [(number, get_std(number)) for number in (-10, -11, -12)]
            try:
                for number, _ in standard:
                    require(set_std(number, None))
                require(create(str(exe), args, None, None, False, 0x00080000, None, str(exe.parent), c.byref(startup), c.byref(proc)))
            finally:
                for number, original in standard:
                    require(set_std(number, original))
        finally:
            delete(attributes)
        close(proc.thread)
        with os.fdopen(msvcrt.open_osfhandle(input_pipe.value, os.O_BINARY), "wb", buffering=0) as keyboard:
            if gallery or full_preview:
                if full_preview:
                    assert saw(transcript, 0, b"Dashboard", 5), "full preview must start on Dashboard"
                    assert saw(transcript, 0, b"v0.1.0-alpha.7", 3), "visible alpha.7 version missing"
                    send_keys(keyboard, "2")
                check_gallery(console, keyboard, transcript, proc.process)
                send_keys(keyboard, "q")
                assert wait(proc.process, 5000) == 0, "gallery did not exit"
                result = w.DWORD()
                require(exit_code(proc.process, c.byref(result)))
                assert result.value == 0
                assert "\ufffd" not in transcript.decode("utf-8", errors="strict")
                print("ConPTY gallery passed: style toggle, seven palettes, resize, scrolling and valid UTF-8")
                return
            deadline = time.monotonic() + 10
            while b"Dashboard" not in transcript and time.monotonic() < deadline:
                time.sleep(0.02)
            assert b"Dashboard" in transcript, f"initial frame absent ({len(transcript)} captured bytes)"
            time.sleep(0.25)
            assert resize_pty(console, Coord(120, 40)) == 0
            time.sleep(0.3)
            logo = "██╗   ██╗██████╗ ████████╗".encode()
            company = b"Vector Runtime Technologies"
            slogan = b"BEYOND THE INTERFACE"
            assert saw(transcript, 0, logo, 2), "TUI logo missing at 120x40"
            assert saw(transcript, 0, company, 2), "company line missing at 120x40"
            assert saw(transcript, 0, slogan, 2), "slogan missing at 120x40"
            for index in range(7):
                start = len(transcript)
                send_keys(keyboard, "t")
                time.sleep(0.2)
                assert saw(transcript, start, logo, 2), f"logo missing in theme cycle {index + 1}"
                assert saw(transcript, start, company, 2), f"company line missing in theme cycle {index + 1}"
            print("TUI logo present in all seven themes at 120x40")
            send_keys(keyboard, "2")
            time.sleep(0.2)
            assert saw(transcript, 0, b"Velvet VPN", 2), "Velvet provider group missing"
            assert saw(transcript, 0, b"Quattro VPN", 2), "Quattro provider group missing"
            assert saw(transcript, 0, b"Manual profiles", 2), "manual group missing"
            assert saw(transcript, 0, b"IMAGE", 2), "image preference missing"
            start = len(transcript)
            send_keys(keyboard, "g")
            assert saw(transcript, start, b"SO ", 2), "ISO style missing"
            send_keys(keyboard, "g")
            time.sleep(0.2)
            start = len(transcript)
            send_keys(keyboard, " ")
            time.sleep(0.2)
            assert saw(transcript, start, "▸".encode(), 2), "Space did not collapse the selected group"
            start = len(transcript)
            send_keys(keyboard, " ")
            time.sleep(0.2)
            assert saw(transcript, start, "▾".encode(), 2), "Space did not expand the selected group"
            start = len(transcript)
            keyboard.write(b"\x1b[<0;30;13M\x1b[<0;30;13m")
            time.sleep(0.2)
            assert saw(transcript, start, "▸".encode(), 2), "mouse click did not collapse the provider group"
            send_keys(keyboard, " ")
            send_keys(keyboard, "l")
            time.sleep(0.2)
            assert saw(transcript, 0, "Ручные профили".encode(), 2), "Russian provider group missing"
            send_keys(keyboard, "1")
            send_keys(keyboard, "l")
            time.sleep(0.2)
            base, at = cpu_seconds(proc.process), time.monotonic()
            time.sleep(5)
            print(f"Idle CPU relative to one core: {(cpu_seconds(proc.process) - base) / (time.monotonic() - at):.2%}")
            working = Memory(cb=c.sizeof(Memory))
            require(memory(proc.process, c.byref(working), working.cb))
            print(f"Preview working set: {working.working / (1024 ** 2):.1f} MiB")
            latency = []
            for key, title in (("2", b"Profiles"), ("1", b"Dashboard")) * 3:
                start, at = len(transcript), time.monotonic()
                send_keys(keyboard, key)
                assert saw(transcript, start, title, 3), f"{title!r} did not receive the key"
                latency.append((time.monotonic() - at) * 1000)
            print(f"Key-to-frame output: median {median(latency):.1f} ms, max {max(latency):.1f} ms")
            base, at = cpu_seconds(proc.process), time.monotonic()
            for key in ("1", "2", "3", "4", "5", "6", "7", "l2", "/", "i", "b", "p", "?"):
                send_keys(keyboard, key)
                for x, y in ((40, 15), (60, 20), (80, 24), (120, 30), (160, 40), (240, 60), (20, 5), (80, 24)):
                    assert resize_pty(console, Coord(x, y)) == 0
                    time.sleep(0.025)
            print(f"Resize CPU relative to one core: {(cpu_seconds(proc.process) - base) / (time.monotonic() - at):.2%}")
            send_keys(keyboard, "l1")
            time.sleep(0.15)
            start = len(transcript)
            keyboard.write(b"\x1b[<0;22;3M\x1b[<0;22;3m")
            print("Mouse after resize: " + ("Profiles opened" if saw(transcript, start, b"Profiles", 1) else "not observed"))
            send_keys(keyboard, "q")
            assert wait(proc.process, 5000) == 0, f"preview did not exit ({len(transcript)} bytes)"
            status = w.DWORD()
            require(exit_code(proc.process, c.byref(status)))
            assert status.value == 0, f"preview exit code {status.value}"
    finally:
        if proc.process:
            if wait(proc.process, 0) == 258:
                terminate(proc.process, 1)  # Only the isolated child of this script.
            close(proc.process)
        close_pty(console)
        reader.join(5)
    text = transcript.decode("utf-8", errors="strict")
    assert "\ufffd" not in text, "ConPTY sent a replacement character"
    for expected in ("Dashboard", "Profiles", "Subscriptions", "Settings", "Профили"):
        assert expected in text, f"missing screen title {expected}"
    assert "🇯🇵" not in text, "system emoji flag was not replaced"
    assert "👩" in text or "🎮" in text, "non-flag emoji missing"
    assert any("\u2801" <= ch <= "\u28ff" for ch in text), "Braille chart missing"
    print(f"ConPTY resize passed (104 resizes, {len(transcript)} bytes, valid UTF-8)")

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("preview", type=Path)
    parser.add_argument("--idle-redraw", action="store_true", help="render every idle tick for the CPU comparison")
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--flag-gallery", action="store_true", help="test the 629-profile gallery")
    modes.add_argument("--full-preview", action="store_true", help="start on Dashboard and test the 629-profile fixture")
    options = parser.parse_args()
    preview = options.preview.resolve(strict=True)
    if preview.name.lower() != "terminal-preview.exe":
        parser.error("use the isolated terminal-preview.exe example")
    run_main(preview, options.idle_redraw, options.flag_gallery, options.full_preview)
