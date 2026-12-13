"""Bounded binary reads from inherited Windows native-messaging pipes."""
from ctypes import WinDLL, byref, create_string_buffer, get_last_error
from ctypes import wintypes
from time import monotonic, sleep

_kernel = WinDLL("kernel32", use_last_error=True)
_kernel.GetStdHandle.argtypes = [wintypes.DWORD]
_kernel.GetStdHandle.restype = wintypes.HANDLE
_kernel.PeekNamedPipe.argtypes = [wintypes.HANDLE, wintypes.LPVOID, wintypes.DWORD,
                                  wintypes.LPDWORD, wintypes.LPDWORD, wintypes.LPDWORD]
_kernel.PeekNamedPipe.restype = wintypes.BOOL
_kernel.ReadFile.argtypes = [wintypes.HANDLE, wintypes.LPVOID, wintypes.DWORD, wintypes.LPDWORD, wintypes.LPVOID]
_kernel.ReadFile.restype = wintypes.BOOL
_kernel.WriteFile.argtypes = _kernel.ReadFile.argtypes
_kernel.WriteFile.restype = wintypes.BOOL


class WindowsPipe:
    def __init__(self):
        self.input = _kernel.GetStdHandle(-10)
        self.output = _kernel.GetStdHandle(-11)

    def read(self, size, timeout):
        end = monotonic() + timeout
        delay = .005
        data = bytearray()
        while len(data) < size:
            available = wintypes.DWORD()
            if not _kernel.PeekNamedPipe(self.input, None, 0, None, byref(available), None):
                return None
            if not available.value:
                remaining = end - monotonic()
                if remaining <= 0:
                    return None
                sleep(min(delay, remaining))
                delay = min(.08, delay * 2)
                continue
            block = min(size - len(data), available.value, 65536)
            buffer = create_string_buffer(block)
            received = wintypes.DWORD()
            if not _kernel.ReadFile(self.input, buffer, block, byref(received), None) or not received.value:
                return None
            data.extend(buffer.raw[:received.value])
            delay = .005
        return data

    def write(self, content):
        data = create_string_buffer(content)
        written = wintypes.DWORD()
        if not _kernel.WriteFile(self.output, data, len(content), byref(written), None) or written.value != len(content):
            raise OSError(get_last_error(), "Could not write native worker response")
