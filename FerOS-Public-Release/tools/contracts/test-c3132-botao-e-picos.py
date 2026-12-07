#!/usr/bin/env python3
"""C3.132: o botao de energia volta a bloquear (uma pressao chegando por dois caminhos) e os picos da "Atualizacao".

Contratos de texto; o comportamento tem testes no fer-core (uma pressao por dois caminhos bloqueia uma vez, o eco
nao acorda) e no amlcore (varredura passiva de GPIO em rodizio).
"""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
U = ROOT 
shell = (U / 'sdk/fer-core/src/shell.rs').read_text()
eng = (U / 'system/drivers/bus/amlcore/src/engine.rs').read_text()
bat = (U / 'system/drivers/bus/amlcore/src/battery.rs').read_text()
gbat = (U / 'system/services/acpi-svc/src/bateria.rs').read_text()  # C21: no acpi-svc
stall = (U / 'apps/shell/src/stall.rs').read_text()
gmain = (U / 'apps/shell/src/main.rs').read_text()
mk = (ROOT / 'Makefile').read_text()

checks = {
    'energia pelo outro caminho em < 0,3 s e a mesma pressao': 'const POWER_DEDUP_S: f32 = 0.3;' in shell and 'src != self.last_pwr_src && self.time - self.last_pwr < POWER_DEDUP_S' in shell,
    'tecla E0 5E e motor ACPI marcados com a origem': 'self.hw_button_from(match code { 0x130 => 1, 0x12E => 2, _ => 0 }, 0)' in shell and 'pub fn hw_button(&mut self, kind: u8) { self.hw_button_from(kind, 1); }' in shell,
    'eco da pressao (tecla soltando, dedo no vidro) nao acorda por 0,5 s': 'const POWER_ECHO_S: f32 = 0.5;' in shell and 'if !power && self.time - self.pwr_off_t < POWER_ECHO_S { return true; }' in shell,
    'teste: uma pressao por dois caminhos bloqueia uma vez': 'c3132_one_press_arriving_twice_locks_once_and_its_echo_does_not_wake' in shell,
    'varredura passiva de GPIO: uma comunidade por segundo': 'self.next_pad = now + 1000; self.pad_scan_one();' in eng and 'fn pad_scan_one(&mut self)' in eng,
    'bateria nao monta o relatorio do EC a cada volta': 'pub fn ec_dump_count(&self) -> usize' in bat and 'let n = d.ec_dump_count();' in gbat,
    'registro fino: etapas acima de 25 ms em travadas-curtas.txt': 'const FINE_MS: u64 = 25;' in stall and '/downloads/travadas-curtas.txt' in stall,
    'rede e animacao medidas por etapa': '"rede: mensagens"' in gmain and '"interface: animacao"' in gmain,
    'contrato ligado ao make test-c3-contracts': 'test-c3132-botao-e-picos.py' in mk,
}
for name, ok in checks.items():
    print(('ok   - ' if ok else 'FAIL - ') + name)
assert all(checks.values())
print(f'C3.132 botao + picos: {len(checks)} contratos ok')
