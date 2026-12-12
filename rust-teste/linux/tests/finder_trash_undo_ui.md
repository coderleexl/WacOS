# Native Finder Trash Undo

Build separately, then let the root agent run the frozen candidate serially:

```sh
python3 tests/finder_trash_undo_ui.py --binary /absolute/path/to/frozen/wacos-linux-preview
```

This script only imports `inventory`, `ink`, `save`, `sha`, and `stop` from the
passed Put Back fixture. It does not execute or modify that flow. Isolation uses
the same `finder_trash_restore.py::sandbox_command`: mount/PID namespaces,
private HOME/XDG, session D-Bus and actual GVfs Trash, plus namespace-owned
Xvfb with a reserved display-zero socket and explicit `:0` refusal. The user's
home, Trash, temporary directory, session/system bus and display are not used.
Only icon assets and an empty compiled-project directory are mounted read-only
in addition to the sandbox's shared system libraries/fonts. Every actual file
mutation is confined to `/fixture/originals` and its private GVfs Trash.

The six focused UI scenarios use actual Delete/Ctrl+Z input:

1. **Single item:** Delete a file, observe its real Trash identity, then Ctrl+Z.
   Its original path/hash must return, the Trash identity must disappear, and
   the restored row must be selected.
2. **One batch:** Shift-select two actual rows and Delete them together. Select
   the surviving row, then press Ctrl+Z once. Both files must return with their
   hashes; only the survivor may remain blue/selected. The restored members
   must not be forcibly selected.
3. **Conflict consumes history:** Perform a real Rename, then Delete another
   file. Create a different file at that deleted file's old path. First Ctrl+Z
   must preserve both destination and trashed payload/URI and display extended
   error status. Second Ctrl+Z must undo the earlier Rename, proving the failed
   Trash step was consumed rather than retried or silently skipped initially.
4. **Text focus:** Delete a file, edit the survivor's name without committing,
   and press Ctrl+Z in the editor. The deleted file must remain in Trash. After
   Escape closes the editor, Ctrl+Z must restore the original file; the editor's
   actual filename must not change.
5. **Tabs share history without navigation:** Delete in one tab, open another
   tab at a different owned directory, and Ctrl+Z. Restore must occur at the
   original path while the current tab/title remains unchanged and its marker
   row is not forcibly selected.
6. **Native windows isolate history:** Delete in the first Finder, create a
   second native Finder with Ctrl+N, and Ctrl+Z there. It must not restore the
   first window's file. Ctrl+Z in the original native XID must still restore it.

Row coordinates derive from the ordinary-folder source layout: toolbar52 +
List header28 + half large row18 => first center98; multiple tabs add30. These
scenarios never click the Trash page, so they do not add its separate38 heading.
Selection pixels are sampled at x600–900, away from file icons and filenames,
so blue file artwork cannot masquerade as a selected row. All restores are
independently verified by actual original-file SHA256 and real GVfs inventory.
The one conflicting Trash payload must remain at the end; all other tested
files must have been restored.

The conflict footer gate detects new extended native status text relative to
the previous short status. It is **not OCR**. The root agent must inspect the
retained `*-history-undo-conflict-error.png` for the expected
`原始位置已存在，未覆盖` wording. An opener stub records unexpected file
activation; it must remain unused.

Each run records frozen binary/script/utility/helper hashes, launch command,
namespace/environment/mount evidence, actual window IDs, input events, native
F12 screenshots, before/after file hashes, and relevant Trash snapshots.
Failures retain partial checks, traceback, logs and passive screen capture.
The app and Xvfb are reaped before the sandbox and temporary files are removed.

Partial deletion, partial/all-expired history, newest-version/date-tie behavior,
byte-exact/non-UTF8 names, and mixed 30-entry history are covered by separate
backend/unit fixtures; this script does not duplicate or claim those native
scopes. No animation/Genie performance claim follows from this input regression.

Candidate `41e1c3f638dc` passes all seven checks in
[run040602](../artifacts/finder-trash-undo-ui/run-20261209-040602-tbgcb3j7/results.json).
The retained conflict image was visually inspected for the expected wording;
its hash and review are recorded beside the results. This uses the same fixture
as the earlier failed run035931: rapid Shift+Down had exposed a product bug in
reading the final frame's modifiers. The product now reads each pressed key's
own modifiers, with failing-before/passing-after real egui regression evidence
in [finder-keyboard-regression](../artifacts/finder-keyboard-regression/results.json).
The original failure remains intact; selection input was not slowed or replaced.
