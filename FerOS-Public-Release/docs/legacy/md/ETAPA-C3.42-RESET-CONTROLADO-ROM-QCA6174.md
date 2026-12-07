# C3.42 — Reset controlado da ROM QCA6174

## Objetivo
Validar a sequência de reset específica do QCA6174 em uma ação explícita do usuário, sem avançar ainda para DMA/Copy Engines.

## Implementação
- Novo cartão em Configurações: `Wi-Fi · reset controlado da ROM (experimental)`.
- Verifica `CAP_PCI`, presença `168C:003E`, Memory Space Enable e mapeamento BAR0.
- Executa `athcore::reset::run`: acorda o SoC, executa cold reset e aguarda `FW_IND_INITIALIZED`.
- Somente se o cold reset retornar `Outcome::Ok`, executa `warm_cpu`. Se houver timeout/perda de resposta, interrompe e não tenta o segundo reset.
- Salva diagnóstico em `/downloads/wifi-rom-reset-diagnostico.txt`, inclusive antes das operações críticas.

## Limites de segurança
- Não habilita bus-master.
- Não escreve nos registradores dos Copy Engines.
- Não inicia DMA, não carrega firmware/board e não envia comandos BMI.
- O cold reset é uma operação real no rádio e pode reinicializá-lo; por isso só ocorre após toque explícito.
- A etapa `warm_cpu` é apenas a parte de reinicialização da CPU do alvo; ainda não equivale à sequência completa de warm reset do `ath10k`, que inclui preparação/limpeza e reinicialização dos Copy Engines.

## Referência
A implementação segue o fluxo QCA6174 do `ath10k`: cold reset, espera de inicialização do alvo e warm reset. A sequência completa de warm reset que manipula Copy Engines fica deliberadamente para etapa posterior, pois o próprio driver alerta para risco de travamento do controlador PCIe se o alvo acessar CE durante reset.

## Validação local
A validação de fonte, contratos e empacotamento não substitui compilação Rust, geração de ISO nem teste físico. Estes últimos precisam ser feitos no ambiente Fedora/Surface Go.
