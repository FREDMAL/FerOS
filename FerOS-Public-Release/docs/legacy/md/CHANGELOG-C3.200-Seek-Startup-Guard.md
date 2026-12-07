# C3.200 — Seek Startup Guard

- Corrige o disparo prematuro do seek automático de sincronização durante a abertura.
- Exige três quadros entregues e relógio em movimento antes de permitir salto automático.
- Evita espera infinita se o estado GPU estiver inconsistente e sem dispositivo associado.
- Preserva seek manual assíncrono e proteção de superfícies por fence.
