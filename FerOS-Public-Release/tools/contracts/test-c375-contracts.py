#!/usr/bin/env python3
from pathlib import Path
root = Path(__file__).resolve().parents[2]
mb = (root / "kernel/src/boot/mbinfo.rs").read_text()
main = (root / "kernel/src/init/mod.rs").read_text()
doc = (root / "docs/legacy/md/ETAPA-C3.75-AUDITORIA-PROVENIENCIA-MULTIBOOT2-MMAP.md").read_text()
checks = {
    "auditoria de tag mmap": "pub fn mmap_audit(info: &[u8]) -> Option<MmapAudit>" in mb,
    "contabiliza tipos desconhecidos sem inferir significado": "!(1..=5).contains(&ty)" in mb,
    "soma bytes desconhecidos com saturacao": "unknown_bytes.saturating_add(len)" in mb,
    "nao altera o mapa / apenas registra": "[MMAP-C375]" in main,
    "nao afirma origem UEFI": "NÃO identifica o significado do tipo 20" in doc,
    "mantem a politica de nao mapear": "não mapeáveis e não alocáveis" in doc or "nao mapeaveis e nao alocaveis" in doc,
}
for name, ok in checks.items(): print(("OK" if ok else "FALHA") + " - " + name)
raise SystemExit(0 if all(checks.values()) else 1)
