# C3.34.1 — Recuperação da base estável e diagnóstico de boot

## Motivo
As versões C3.33 e C3.34 foram reportadas como travando após a animação inicial, no momento de abrir o shell Fer. A C3.29 foi confirmada pelo usuário como funcional. Sem log serial, não é seguro atribuir a causa a um único commit.

## Estratégia
Esta versão retorna à fonte C3.29 e não inclui as mudanças IPC de C3.31/C3.32 nem a classificação de falhas de C3.34. Mantém a funcionalidade comprovada até C3.29.

Foram adicionados somente marcadores seriais de diagnóstico em três fronteiras: início do grupo gráfico, entrada Ring 3 por processo e retorno ao kernel.

## Como interpretar o serial
- Sem `[BOOT-GUI] iniciando`: o travamento é anterior à chamada do grupo gráfico.
- Com `[BOOT-PROC] entrando Ring 3: ... root_manager` e sem retorno: investigar entrada/execução do Root Manager.
- Com entrada do processo `fer` e sem retorno: investigar inicialização do shell em Ring 3.
- Com `[BOOT-PROC] retorno Ring 3`: o processo devolveu controle; a linha `raw` identifica a fronteira de saída.

## Limites
Este pacote é uma recuperação da última base funcional e uma versão de diagnóstico, não uma alegação de correção definitiva da causa raiz. A compilação Rust, ISO e boot físico precisam ser verificados no Fedora/Surface Go.
