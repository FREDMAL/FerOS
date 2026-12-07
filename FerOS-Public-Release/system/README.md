# Sistema (Ring 3)

- `supervisor/` — primeiro processo de sistema (modelo C1).
- `runtime/` — `fer-rt` (runtime Ring 3, alvo `x86_64-fer-user.json`, `link.ld`),
  `corocore`, `netcore`, `web-engine/jscore`, `media/{jpegcore,mp3core,fermedia}`, `libc-fer` (reservado).
- `drivers/` — `drivercore` e drivers por classe: `storage/` (`disk-svc`, `disk-model`),
  `bus/` (`xhcicore`, `acpicore`, `amlcore`), `display/` (`gpucore`, `hd615-video`),
  `audio/` (`hdacore`, `hdmi-audio`), `input/` (`touchcore`, `sensorcore`, `hid-keyboard`),
  `network/` (`athcore`, `wificore`, `wifi-diag`, `mrvl-wifi`).
- `services/` — `display-svc` (janelas), `media-svc` (FerMedia), `net-svc` (rede),
  `storage-svc/fatcore` (partições e FAT), `security-svc/root-manager` (política).

Os programas (`disk-svc`, `net-svc`, `media-svc`, `display-svc`, `wifi-diag`) são
compilados por `tools/build/build-userland.sh` e entram na ISO como módulos NXIMG1.
