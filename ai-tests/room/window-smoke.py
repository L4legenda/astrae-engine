import argparse
import ctypes
from ctypes import wintypes
from pathlib import Path
import subprocess
import time

from PIL import ImageGrab

ROOT = Path(__file__).resolve().parents[2]
USER = ctypes.windll.user32
USER.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
WINDOW_CALLBACK = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
USER.EnumWindows.argtypes = WINDOW_CALLBACK, wintypes.LPARAM
USER.GetWindowThreadProcessId.argtypes = wintypes.HWND, ctypes.POINTER(wintypes.DWORD)
USER.GetClientRect.argtypes = wintypes.HWND, ctypes.POINTER(wintypes.RECT)
USER.ClientToScreen.argtypes = wintypes.HWND, ctypes.POINTER(wintypes.POINT)
USER.IsWindowVisible.argtypes = (wintypes.HWND,)
USER.SetWindowPos.argtypes = wintypes.HWND, wintypes.HWND, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wintypes.UINT
USER.PostMessageW.argtypes = wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM
SCAN = {"W": 0x11, "A": 0x1e, "D": 0x20, "E": 0x12}


def window_for(pid):
    windows = []

    @WINDOW_CALLBACK
    def callback(hwnd, _):
        owner = wintypes.DWORD()
        USER.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid and USER.IsWindowVisible(hwnd):
            windows.append(hwnd)
        return True

    USER.EnumWindows(callback, 0)
    return windows[0] if windows else None


def screenshot(hwnd):
    rect, origin = wintypes.RECT(), wintypes.POINT()
    if not USER.GetClientRect(hwnd, ctypes.byref(rect)) or not USER.ClientToScreen(hwnd, ctypes.byref(origin)):
        raise ctypes.WinError()
    return ImageGrab.grab(bbox=(origin.x, origin.y, origin.x + rect.right, origin.y + rect.bottom), all_screens=True)


def hold(hwnd, key, seconds):
    data = 1 | (SCAN[key] << 16)
    if not USER.PostMessageW(hwnd, 0x100, ord(key), data):
        raise ctypes.WinError()
    time.sleep(seconds)
    if not USER.PostMessageW(hwnd, 0x101, ord(key), data | 0xC0000000):
        raise ctypes.WinError()
    time.sleep(0.10)


def panel(image, active):
    x, y = image.width // 2, image.height // 2
    region = image.convert("RGB").crop((x - 120, y - 100, x + 120, y + 100))
    if active:
        return sum(g > 1.5 * r and g > 1.35 * b and g > 75 for r, g, b in region.get_flattened_data())
    return sum(r > 2.2 * g and r > 2.0 * b and r > 75 for r, g, b in region.get_flattened_data())


def main():
    parser = argparse.ArgumentParser(description="Exercise the room through the Windows game window.")
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    with subprocess.Popen(
        [args.binary.resolve(), "--play", ROOT / "ai-tests/room/room.json"],
        cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE, creationflags=subprocess.CREATE_NO_WINDOW,
    ) as process:
        try:
            until = time.monotonic() + 10
            hwnd = None
            while hwnd is None and process.poll() is None and time.monotonic() < until:
                hwnd = window_for(process.pid)
                time.sleep(.05)
            if hwnd is None:
                raise RuntimeError("room window did not appear")
            if not USER.SetWindowPos(hwnd, ctypes.c_void_p(-1), 35, 40, 1000, 665, 0x10):
                raise ctypes.WinError()
            time.sleep(.6)
            screenshot(hwnd).save(args.output / "room-closed.png")
            hold(hwnd, "W", 1.12)
            hold(hwnd, "D", 0.47)
            before = screenshot(hwnd)
            if panel(before, False) < 150:
                raise RuntimeError("red switch is not in front of the camera")
            hold(hwnd, "E", 0.10)
            time.sleep(1.05)
            if panel(screenshot(hwnd), True) < 150:
                raise RuntimeError("interact did not turn the switch green")
            hold(hwnd, "A", .47)
            screenshot(hwnd).save(args.output / "room-open.png")
            hold(hwnd, "W", 1.23)
            screenshot(hwnd).save(args.output / "room-crossed.png")
            USER.PostMessageW(hwnd, 0x10, 0, 0)
            stdout, stderr = process.communicate(timeout=6)
            if process.returncode or b"(Vulkan)" not in stdout:
                raise RuntimeError(f"room failed: {stdout!r} {stderr!r}")
            print("Room rendered in its window; WASD moved the camera and E changed the switch.")
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=5)


if __name__ == "__main__":
    main()

