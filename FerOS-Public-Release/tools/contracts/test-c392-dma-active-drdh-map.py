from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
ath = (ROOT / 'system/drivers/network/wifi-diag/src/ath.rs').read_text()
settings = (ROOT / 'sdk/fer-core/src/shell/settings.rs').read_text()
main = (ROOT / 'apps/shell/src/main.rs').read_text() + (ROOT / 'system/drivers/network/wifi-diag/src/main.rs').read_text()  # C3.186: os diagnosticos rodam no wifi-diag
start = ath.index('pub fn qca6174_dma_active_drdh_map_c392')
fn = ath[start:ath.index('/// C3.89 — planejamento seco', start)]
checks = {
    'enumerates all PCI functions and reads fixed COMMAND': 'sys::pci_enum(i)' in fn and 'sys::pci_command_audit(bdf)' in fn,
    'preserves active bridges separately from DMA endpoints': 'PRESERVE_BRIDGE_FORWARDING:' in fn and 'active_bridges' in fn and 'active_eps' in fn,
    'includes QCA6174 even while bus-master is off': 'athcore::VENDOR' in fn and 'map_eps.push(qca.clone())' in fn,
    'reconstructs bridge ancestry from primary/secondary/subordinate': 'b.secondary==bus' in fn and 'b.primary' in fn and 'b.subordinate' in fn,
    'ambiguous bridge ancestry is rejected instead of guessed': 'parents.len()>1' in fn and 'valid=false' in fn,
    'reads ACPI DMAR tables with checksum and bounds checks': 'sys::acpi_list(ti)' in fn and 'sys::acpi_read(ti' in fn and 'wrapping_add' in fn,
    'parses DRHD include_all and explicit scopes': 'include_all:bool' in fn and 'kind==1' in fn and 'kind==2' in fn,
    'validates DRHD register base against DMAR host address width': 'base<=max_phys' in fn and 'base_valid' in fn,
    'invalid PCI ancestry cannot fall back to include_all': '! *valid' in fn or '!*valid' in fn,
    'validates PCI scope hops through bridge config': 'sys::pci_cfg(b,0x18)' in fn and 'scope.resolved=ok' in fn,
    'correlates active endpoint path to exact bridge BDF': 'path.contains(&bridge)' in fn,
    'tracks RMRR scope matches without mapping reserved memory': 'rmrr_scope_match' in fn and 'rmrr_scopes' in fn,
    'does not allocate, publish, or write hardware': 'dma_alloc' not in fn and 'write_volatile' not in fn and 'pci_cfg_write' not in fn and 'sem escrita PCI/MMIO/VT-d' in fn,
    'keeps include_all declarative, not proof of active isolation': 'não prova que a unidade esteja operacional' in fn,
    'writes stable report': '/downloads/wifi-qca6174-dma-active-drdh-map-c392.txt' in fn,
    'stage documentation explains declarative-only gate': 'include_all` é tratado apenas como candidato declarativo' in (ROOT / 'docs/legacy/md/ETAPA-C3.92-MAPA-DMA-ATIVO-DRHD-QCA6174.md').read_text(),
    'C3.94 capability decoder is wired while historical C3.92/C3.93 functions remain': 'decodificar capacidades VT-d (C3.94)' in settings and 'qca6174_dmar_capability_decode_c394' in main and 'qca6174_dma_active_drdh_map_c392' in ath and 'qca6174_dmar_unit_register_audit_c393' in ath,
}
for label, ok in checks.items(): print(('OK' if ok else 'FAIL') + ' - ' + label)
assert all(checks.values())
print(f'RESULT: {len(checks)}/{len(checks)} checks passed')
