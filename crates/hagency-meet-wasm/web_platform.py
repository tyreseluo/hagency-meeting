"""Prepare a private copy of the pinned Web backend. Never edit Cargo's cache."""
from pathlib import Path
import shutil
import sys

src = Path(sys.argv[1])
dst = Path(sys.argv[2])
shutil.copytree(src / "src", dst / "src", dirs_exist_ok=True)
(dst / "hal/src").mkdir(parents=True, exist_ok=True)
shutil.copy2(src / "hal/src/window_controls.rs", dst / "hal/src")


def replace(file, old, new):
    path = dst / "src/os" / file
    text = path.read_text()
    if text.count(old) != 1:
        raise SystemExit(f"Review Makepad Web compatibility in {file}")
    path.write_text(text.replace(old, new))


# d051cc3 starts the worker budget on the first pointer or keyboard event.
# Instant::now traps on Wasm, and --no-threads has no workers to schedule.
replace("cx_shared.rs", "if crate::thread::ends_warmup(event) {",
        'if !cfg!(target_arch = "wasm32") && crate::thread::ends_warmup(event) {')
# The browser's semantic text controls already own selection, input methods
# and clipboard menus. Only the native backends need these additional ops.
replace("web/web.rs", "CxOsOp::SetWindowCaption(..) => {}",
        """CxOsOp::SetWindowCaption(..)
        | CxOsOp::SyncImeState { .. }
        | CxOsOp::ShowClipboardActions { .. }
        | CxOsOp::HideClipboardActions => {}""")
