# Native Finder Put Back regression

Run only when the root agent releases the native/GPU slot:

```sh
python3 tests/finder_trash_ui.py --binary /absolute/path/to/frozen/wacos-linux-preview
```

The script uses `finder_trash_restore.py::sandbox_command`, already exercised
against the real GVfs Trash backend. Bubblewrap exposes `/usr` read-only and a
single writable fixture, with private HOME/XDG/runtime/PID/mount namespace and
session D-Bus. The host HOME, `/tmp`, session bus and mounted data volumes are
not exposed. Only icon assets and an empty directory satisfying the binary's
compiled asset path are additionally mounted read-only. Xvfb runs **inside**
this namespace, chooses its own display, and must not select `:0`. A private
filesystem socket reserves that number; no host display is queried or used.
This does not require changing the user's desktop or compositor.

`GIO_USE_VFS=gvfs` and `gio mount trash:///` establish actual URI access. The
test refuses unexpected original paths and never substitutes enumeration of a
plain local Trash directory for the Finder/GVfs path. It uses a frozen binary
copy and records script/helper/binary hashes, launch command, mount table,
native window IDs, inputs, screenshots, Trash identities and file hashes.
Native/GVfs execution requires the permitted sandbox escalation on this host;
a denied socket namespace is a setup failure, not a UI result.

The focused flow is:

1. Create two actual temporary text files, trash them through GIO, and read
   their real `trash::orig-path` attributes. Recreate the second destination
   with different bytes, establishing an actual no-overwrite conflict.
2. Open the native Finder directly at `trash:///`, switch to List, and wait
   for both rows. Right-click the first owned entry. Verify the source menu
   card and its enabled first-row highlight before clicking **放回原处**.
3. Require the first file to reappear at its exact original path with its
   original SHA256; require its Trash object to disappear. The current Finder
   title must stay in Trash. The remaining item's actual filename glyph mask
   must move from row two to row one (IoU ≥0.90), and row two must become empty.
   No navigation or F5 refresh is used to manufacture that update.
4. Right-click the remaining entry and choose the same first action. Require
   both the existing destination and original Trash bytes/URI to survive.
   Require extended text to appear in the native status region relative to the
   preceding short completion message; retain the full error screenshot.

The error pixel check is **not OCR**. The root agent must inspect
`*-conflict-visible-error.png` to confirm the actual prefix
`原始位置已存在，未覆盖：`. The result names this limitation explicitly rather
than treating arbitrary text pixels as exact-string recognition. Source menu
metrics are pad 5, row 24, separator 11: this five-item/two-separator Trash menu
is 152 px high, with its first item selected by actual hover pixels. The dynamic
190–380 px width is measured at the native card edge before any click.

Failures retain logs, passive screen capture, completed stage screenshots,
events, initial/final file manifests, and partial results before cleanup. The
private application/Xvfb are reaped, the PID namespace/session bus terminate
their GVfs children, and the temporary real files are removed after evidence is
copied out. Folder, symlink, non-UTF8 and batch-policy cases belong to the
separate real-GIO backend fixture; this UI test does not claim those scopes.

The [1b1ffec8 native run](../artifacts/finder-trash-ui/run-20261209-033852-0w_py_9l/results.json)
passes all six checks; its [visual review](../artifacts/finder-trash-ui/run-20261209-033852-0w_py_9l/visual-review.json)
confirms the actual error prefix in the retained image. This run uses UI fixture
`869a6a77…` and sandbox helper `5aac8397…`, recorded in its result. The private
application and Xvfb were reaped, and the temporary file tree was removed.

Two earlier failures remain in the artifacts: `033646-xjk7u1dv` lacked the
read-only `/etc/alternatives` links needed to load NumPy's BLAS libraries;
`033723-xp26ms1q` captured the real two-item Trash list but sampled ordinary
folder coordinates. The corrected coordinates include the actual 38-DIP Trash
heading below the toolbar (`finder_window.rs`), placing the first row center
at y=136. Neither correction changes the application or the assertion thresholds.
