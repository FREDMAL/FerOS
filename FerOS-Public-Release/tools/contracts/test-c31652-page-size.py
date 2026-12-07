#!/usr/bin/env python3
from pathlib import Path

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
src = Path('kernel/src/runtime/mod.rs').read_text()
assert 'use crate::ring0::mm::PAGE_SIZE;' in src
assert '#[cfg(target_os = "none")]' in src
assert 'bytes <= pages as u64 * PAGE_SIZE' in src
print('C3.165.2 PAGE_SIZE import: 3/3')
