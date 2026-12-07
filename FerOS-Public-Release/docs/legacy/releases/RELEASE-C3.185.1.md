# FerOS C3.185.1 — correção: "O processo do Arquivos não abriu (Kernel(-1))"

Base: C3.185.

## O defeito
Ao abrir o Arquivos aparecia "O app Arquivos parou — O processo do Arquivos não abriu (Kernel(-1))". O navegador
separado da C3.184 tinha o mesmo defeito, porque usa o mesmo caminho.

**Causa:** −1 é `EPERM`, e quem recusava era o kernel, na hora de criar o processo.
- A interface pedia para o processo novo poder mandar mensagens ao **endpoint 2**, um número fixo que o protocolo de
  apps supunha ser o dela.
- Mas a interface nasce do Root Manager com um número dado pelo kernel na partida (3 em diante). Ela não é o
  endpoint 2.
- O kernel só deixa um processo autorizar destinos que ele mesmo alcança (`tree::check_spawn`), por isso recusava.
- O `net-svc` e o FerMedia nunca tiveram o problema: eles pedem "pode falar com o pai" (bit 0), e o kernel liga o filho
  ao endpoint de verdade da interface.

## A correção
- A interface lança o Arquivos com "pode falar com o pai" (máscara 1). O navegador recebe o mesmo, mais o serviço de
  rede.
- Os processos `files-app` e `web-app` **aprendem o endpoint da interface** pela primeira mensagem que recebem dela, a
  configuração. Só a interface alcança o processo, então quem mandou é ela. Daí em diante tudo vai para esse número:
  apresentação, título, superfície, quadros e pedidos de pendrive.
- `nxrt::app_protocol` ganhou `set_parent_endpoint` e `parent_endpoint`, e `publish_surface` e `present_surface` usam
  o número aprendido. O padrão continua 2, então os outros apps não mudam.
- O teste do kernel `c3185_apps_reach_the_interface_through_the_parent_bit_not_a_fixed_endpoint` reproduz a situação da
  interface: endpoint 3, alcançando o Root Manager e a rede.
  - Pedir o endpoint 2 dá `EPERM`.
  - Pedir "o pai" dá o endpoint 3.
- Contrato `test-c3185-arquivos-processo.py`: 20/20. A versão do userland é `0.24.0-C3.185.1`.

## Limites
- **Ainda não testado no Surface Go.** A regra do kernel foi conferida no teste acima, que roda no PC, mas o caminho
  inteiro só se confirma no aparelho.
- Os apps `.fer` abertos pelo Instalador (o `fer-demo`, por exemplo) ainda são lançados com o endpoint 2. Eles devem
  ter o mesmo `Kernel(-1)`. Corrigir pede uma mudança no começo desses apps, porque eles falam com a interface antes de
  receber qualquer coisa dela. Fica para uma próxima versão.
