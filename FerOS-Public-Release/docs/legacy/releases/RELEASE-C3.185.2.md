# FerOS C3.185.2 — todos os apps falam com a interface pelo endpoint de verdade

Base: C3.185.1.

## O que faltava
A C3.185.1 corrigiu o `Kernel(-1)` do Arquivos e do navegador separados. Os apps `.fer` abertos pelo Instalador (o
`fer-demo`, o App Server e qualquer pacote novo) ainda eram lançados pedindo o **endpoint 2**, um número fixo, e o
kernel recusava do mesmo jeito: a interface não é o 2, e só pode autorizar destinos que ela mesma alcança.

Esses apps falam com a interface **antes** de receber qualquer coisa dela: o primeiro passo é "olá" e o título. Por
isso não dava para aprender o número pela configuração, como fazem o Arquivos e o navegador.

## A correção (vale para todos os apps)
- **Lançamento:** a interface lança todo app com "pode falar com o pai" (`app_protocol::TO_PARENT`, bit 0). O kernel
  liga o app ao endpoint de verdade dela, que é o mesmo caminho do `net-svc` e do FerMedia, que sempre funcionaram.
- **"Eu sou o seu pai":** logo depois de criar o processo, o `AppManager` (`launch`, `launch_file` e
  `launch_discovered`) manda ao app a mensagem `KIND_PARENT` (0xA168). O kernel carimba quem mandou, então o app fica
  sabendo o número da interface.
- **No app (`nxrt::app_protocol`):** na primeira vez que o app fala com a interface, `parent_endpoint()` espera essa
  mensagem por até 3 s, porque o app pode começar a rodar antes de ela chegar. Depois usa sempre o número aprendido.
  - `send_parent`, `publish_surface` e `present_surface` usam esse número.
  - `poll_input` também reconhece a mensagem.
  - Sem ela (uma interface antiga), o app volta ao 2 de antes.
- O `fer-demo` e o App Server trocaram `sys::send(PARENT_ENDPOINT, …)` por `app_protocol::send_parent(…)`.
- O Arquivos e o navegador aprendem pela mesma mensagem e também pela configuração.
- Os contratos antigos (C3.160, C3.161, C3.163 e C3.165) foram ajustados para `TO_PARENT`. O contrato
  `test-c3185-arquivos-processo.py` está em 22/22. A versão do userland é `0.24.0-C3.185.2`.

## Limites
- **Ainda não testado no Surface Go.** A regra do kernel foi conferida no teste
  `c3185_apps_reach_the_interface_through_the_parent_bit_not_a_fixed_endpoint`, que roda no PC. Os testes do `nxrt`
  não compilam aqui, um problema antigo, então a espera pelo "eu sou o seu pai" foi revisada à mão.
- Um app compilado com um `nxrt` antigo, que ainda manda para o 2 fixo, continua sem falar com a interface. Recompilar
  com este `nxrt` resolve.
- No primeiro envio, o app espera até 3 s pelo "eu sou o seu pai". Na prática ele chega logo, então a espera é curta.
