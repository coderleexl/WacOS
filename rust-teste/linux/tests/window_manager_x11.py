#!/usr/bin/env python3
"""Read-only adapter smoke test against private Xvfb fixture windows.

Requires Xvfb, libX11 and rustc; no Python packages or window manager required.
Never connects to the user's DISPLAY or invokes activation/minimization.
Run: python3 tests/window_manager_x11.py [--rustc /path/to/rustc]
"""

import argparse
import ctypes as c
import ctypes.util
import json
import os
from pathlib import Path
import select
import shutil
import socket
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rustc", default=shutil.which("rustc") or str(Path.home() / ".cargo/bin/rustc"))
    args = parser.parse_args()
    project = Path(__file__).resolve().parents[1]
    x11 = c.CDLL(ctypes.util.find_library("X11"))
    x11.XOpenDisplay.argtypes = [c.c_char_p]
    x11.XOpenDisplay.restype = c.c_void_p
    x11.XDefaultRootWindow.argtypes = [c.c_void_p]
    x11.XDefaultRootWindow.restype = c.c_ulong
    x11.XCreateSimpleWindow.argtypes = [c.c_void_p, c.c_ulong, c.c_int, c.c_int, c.c_uint, c.c_uint, c.c_uint, c.c_ulong, c.c_ulong]
    x11.XCreateSimpleWindow.restype = c.c_ulong
    x11.XInternAtom.argtypes = [c.c_void_p, c.c_char_p, c.c_int]
    x11.XInternAtom.restype = c.c_ulong
    x11.XChangeProperty.argtypes = [c.c_void_p, c.c_ulong, c.c_ulong, c.c_ulong, c.c_int, c.c_int, c.POINTER(c.c_ubyte), c.c_int]
    x11.XMapWindow.argtypes = [c.c_void_p, c.c_ulong]
    x11.XSync.argtypes = [c.c_void_p, c.c_int]
    x11.XCloseDisplay.argtypes = [c.c_void_p]

    with tempfile.TemporaryDirectory(prefix="wacos-window-fixture-") as temporary:
        directory = Path(temporary)
        # Fail clearly inside sandboxes that prohibit Unix listeners; otherwise
        # Xvfb -displayfd repeatedly retries display numbers and floods its log.
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
            probe.bind(str(directory / "socket-check"))
        source = directory / "fixture.rs"
        source.write_text(
            "#![allow(dead_code)]\n"
            f"#[path = {json.dumps(str(project / 'src/system_status.rs'))}] mod system_status;\n"
            f"#[path = {json.dumps(str(project / 'src/window_manager.rs'))}] mod window_manager;\n"
            r'''
use window_manager::{ApplicationIdentity, WindowBackend, WindowSnapshot};
fn main() {
    let mut ready = String::new();
    std::io::stdin().read_line(&mut ready).unwrap();
    let apps = vec![ApplicationIdentity {
        desktop_id: "org.wacos.Fixture.desktop".into(),
        startup_wm_class: Some("WacOSTestEditor".into()),
        executable: "/nonexistent/fixture".into(),
    }];
    let snapshot = WindowSnapshot::request(apps)
        .recv_timeout(std::time::Duration::from_secs(4)).unwrap();
    assert_eq!(snapshot.backend, WindowBackend::X11);
    assert!(snapshot.available, "{:?}", snapshot.unavailable);
    assert!(!snapshot.partial, "{:?}", snapshot.unavailable);
    assert_eq!(snapshot.windows.len(), 2, "{:?}", snapshot.windows);
    assert_eq!(snapshot.windows[0].title, "你好 — notes \"draft\"");
    assert_eq!(snapshot.windows[0].class, "WacOSTestEditor");
    assert_eq!(snapshot.windows[0].minimized, Some(false));
    assert!(snapshot.windows[0].active);
    assert_eq!(snapshot.windows[1].minimized, Some(true));
    assert!(!snapshot.windows[1].active);
    assert_eq!(snapshot.for_app("org.wacos.Fixture.desktop").count(), 2);
    assert!(snapshot.unavailable.is_empty());
    println!("Xvfb read-only snapshot passed: Unicode title, WM_CLASS, PID, active/hidden state, app association, own-window and Dock exclusion");
}
'''
        )
        binary = directory / "fixture"
        subprocess.run([args.rustc, "--edition", "2021", str(source), "-o", str(binary)], check=True)
        reader, writer = os.pipe()
        display = None
        process = None
        with (directory / "xvfb.log").open("w") as log:
            server = subprocess.Popen(["Xvfb", "-displayfd", str(writer), "-screen", "0", "640x480x24", "-nolisten", "tcp"], pass_fds=(writer,), stdout=log, stderr=log)
            os.close(writer)
            try:
                if not select.select([reader], [], [], 5)[0]:
                    raise RuntimeError("Private Xvfb did not start within five seconds")
                number = os.read(reader, 64).decode().strip()
                if not number.isdigit():
                    with (directory / "xvfb.log").open() as diagnostic:
                        raise RuntimeError(diagnostic.read(4096))
                address = f":{number}"
                display = x11.XOpenDisplay(address.encode())
                if not display:
                    raise RuntimeError("Cannot connect to private Xvfb fixture")
                root = x11.XDefaultRootWindow(display)

                def atom(name):
                    return x11.XInternAtom(display, name.encode(), 0)

                def prop(window, name, kind, values):
                    if isinstance(values, bytes):
                        data = (c.c_ubyte * len(values)).from_buffer_copy(values)
                        width = 8
                    else:
                        data = (c.c_ulong * len(values))(*values)
                        width = 32
                    x11.XChangeProperty(display, window, atom(name), atom(kind), width, 0, c.cast(data, c.POINTER(c.c_ubyte)), len(values))

                windows = []
                for index in range(4):
                    window = x11.XCreateSimpleWindow(display, root, 20 * index, 20 * index, 200, 120, 0, 0, 0)
                    windows.append(window)
                    prop(window, "WM_CLASS", "STRING", b"fixture-editor\0WacOSTestEditor\0")
                    prop(window, "_NET_WM_NAME", "UTF8_STRING", '你好 — notes "draft"'.encode())
                    prop(window, "_NET_WM_PID", "CARDINAL", [os.getpid()])
                    prop(window, "_NET_WM_WINDOW_TYPE", "ATOM", [atom("_NET_WM_WINDOW_TYPE_DOCK" if index == 2 else "_NET_WM_WINDOW_TYPE_NORMAL")])
                    prop(window, "_NET_WM_STATE", "ATOM", [atom("_NET_WM_STATE_HIDDEN")] if index == 1 else [])
                    prop(window, "WM_STATE", "WM_STATE", [3 if index == 1 else 1, 0])
                    x11.XMapWindow(display, window)
                prop(root, "_NET_CLIENT_LIST", "WINDOW", windows)
                prop(root, "_NET_CLIENT_LIST_STACKING", "WINDOW", windows)
                prop(root, "_NET_ACTIVE_WINDOW", "WINDOW", [windows[0]])
                environment = dict(os.environ, DISPLAY=address, XDG_SESSION_TYPE="x11")
                environment.pop("WAYLAND_DISPLAY", None)
                process = subprocess.Popen([str(binary)], env=environment, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
                prop(windows[3], "_NET_WM_PID", "CARDINAL", [process.pid])
                x11.XSync(display, 0)
                stdout, stderr = process.communicate("ready\n", timeout=5)
                if process.returncode:
                    raise RuntimeError(f"Snapshot fixture failed:\n{stdout}{stderr}")
                print(stdout.strip())
            finally:
                os.close(reader)
                if process is not None and process.poll() is None:
                    process.kill()
                    process.wait(timeout=2)
                if display:
                    x11.XCloseDisplay(display)
                server.terminate()
                server.wait(timeout=2)


if __name__ == "__main__":
    main()
