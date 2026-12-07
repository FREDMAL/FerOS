# C3.107.1 — a interface gráfica não abria ("modulo 'gui' ausente")

## O problema
- O registro de boot terminava com `[GUI] modulo 'gui' ausente; sem interface grafica.`, mesmo com o módulo na ISO.
- **Causa:** o kernel só aceitava um módulo `gui` de até **24 MiB**. Com o motor de JavaScript, a rede em paralelo e o
  app Vídeos, a imagem da GUI passou para **25,7 MB**, e o kernel a tratava como inexistente.
- **Segundo problema, no mesmo registro:** `kernel_frame_pool capacity=12288`, ou seja, o pool de reserva de 48 MiB.
  - Em boot por BIOS (o QEMU padrão), não existe mapa EFI, e a regra da C3.95 bloqueava o pool automático e ficava
    com a reserva.
  - Com só 48 MiB, a GUI (que precisa de no mínimo 96 MiB de heap) também não teria memória para nascer.

## A correção
- O teto do módulo `gui` (e do `net`) passou para **96 MiB**.
- Se um dia a imagem passar do teto, o registro diz o tamanho e o teto, em vez de "ausente".
- **Boot por BIOS:** nenhuma marca de EFI significa que não há EFI Runtime para proteger, então o pool automático é
  liberado. **Boot por UEFI** (o Surface Go) sem um mapa EFI único e bem formado continua bloqueado, como na C3.95.
- **Contrato novo** (`scripts/test-c3107-rede-paralela-fetch.py`), que confere:
  - o teto do kernel;
  - que a GUI compilada cabe nele;
  - a regra do boot por BIOS.

## Para testar
- Grave a ISO nova.
- O registro deve mostrar `[GUI] modulo 'gui' 25704353 bytes; tela …`.
- No QEMU por BIOS, a linha `[MM-C395] pool automatico aprovado` deve aparecer, e `kernel_frame_pool` deve trazer bem
  mais que 12288 páginas.
