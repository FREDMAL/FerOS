"""Leitura de módulos Rust que foram divididos em vários arquivos.

C15: `kernel/src/runtime/mod.rs` (2,7 mil linhas na C3.201) virou um diretório com
um arquivo por responsabilidade (`platform.rs`, `disk.rs`, `process.rs`,
`kobj_calls.rs`, `group.rs`, `power.rs`, `syscall_entry.rs`, `exceptions.rs`). Os contratos
herdados verificam trechos do módulo inteiro; para eles, ler `runtime/mod.rs`
continua significando "o módulo runtime": `install()` faz a leitura desse caminho
devolver o `mod.rs` seguido dos demais arquivos do diretório, na ordem `ORDER`.

Também na C15 os números de syscall e as capabilities passaram a ter uma fonte só,
`sdk/fer-abi/src/syscall.rs`, que o kernel (`kernel/src/syscall/mod.rs`) e o
runtime (`system/runtime/fer-rt/src/abi.rs`) reexportam. Para os contratos, ler
um desses dois arquivos devolve o arquivo seguido do catálogo.
Nenhum outro caminho muda.
"""
import builtins
import io
import pathlib

# arquivo de entrada do módulo (relativo à raiz) -> diretório do módulo
SPLIT_MODULES = {"kernel/src/runtime/mod.rs": "kernel/src/runtime"}
# Ordem de leitura: a mesma em que as seções apareciam no arquivo único da C3.201
# (alguns contratos conferem a ordem de trechos). Arquivos fora da lista vêm depois.
ORDER = ["platform.rs", "disk.rs", "process.rs", "kobj_calls.rs", "group.rs", "power.rs", "syscall_entry.rs", "exceptions.rs"]
# arquivo que reexporta -> arquivos cujo conteúdo ele passou a reexportar
REEXPORTS = {
    "kernel/src/syscall/mod.rs": ["sdk/fer-abi/src/syscall.rs"],
    "system/runtime/fer-rt/src/abi.rs": ["sdk/fer-abi/src/syscall.rs"],
}
_ROOT = pathlib.Path(__file__).resolve().parents[2]
_TARGETS = {(_ROOT / k).resolve(): (_ROOT / v).resolve() for k, v in SPLIT_MODULES.items()}
_EXTRA = {(_ROOT / k).resolve(): [(_ROOT / x).resolve() for x in v] for k, v in REEXPORTS.items()}
_orig_read_text = pathlib.Path.read_text
_orig_open = builtins.open


def module_text(entry: pathlib.Path) -> str:
    parts = [_orig_read_text(entry, encoding="utf-8")]
    if entry in _TARGETS:
        d = _TARGETS[entry]
        files = sorted((p for p in d.glob("*.rs") if p.resolve() != entry),
                       key=lambda p: (ORDER.index(p.name) if p.name in ORDER else len(ORDER), p.name))
        parts += [_orig_read_text(p, encoding="utf-8") for p in files]
    parts += [_orig_read_text(p, encoding="utf-8") for p in _EXTRA.get(entry, [])]
    return "\n".join(parts)


def _target(p):
    try:
        r = pathlib.Path(p).resolve()
        return r if (r in _TARGETS or r in _EXTRA) else None
    except (TypeError, OSError):
        return None


def install():
    def read_text(self, *a, **k):
        t = _target(self)
        return module_text(t) if t else _orig_read_text(self, *a, **k)

    def open_(file, mode="r", *a, **k):
        t = _target(file) if isinstance(file, (str, pathlib.PurePath)) else None
        if t and "r" in mode and "b" not in mode and "+" not in mode:
            return io.StringIO(module_text(t))
        return _orig_open(file, mode, *a, **k)

    pathlib.Path.read_text = read_text
    builtins.open = open_
