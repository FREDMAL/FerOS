# C3.111 — diagnóstico separado do decoder e da conversão RGB

## Objetivo
Separar, no log serial, o tempo gasto em `VideoStream::next_frame` (leitura/decodificação e ordenação dos quadros) do tempo gasto na conversão YUV→RGB. As medições do Surface Go mostraram 35,9–47,1 ms em “Vídeo”, mas o monitor anterior não separava esses dois estágios.

## Alterações
- Acumula o tempo de chamadas a `next_frame` e de conversão RGB.
- A cada 30 quadros exibidos registra `[fer] video C3.111` com totais e médias por quadro.
- Mantém o workspace RGB persistente, a política de descarte de quadros e a sincronização existentes.
- Não ativa decodificação Intel por hardware nem altera o resultado visual do vídeo.

## Como testar
1. Compile e inicialize no mesmo Surface Go.
2. Reproduza o mesmo arquivo 1080p usado nas medições C3.108/C3.109 por pelo menos 30 quadros.
3. Capture a saída serial com a linha `[fer] video C3.111`.
4. Compare `decode` e `RGB`: se `decode` dominar, o próximo trabalho deve ser aceleração/otimização do codec; se `RGB` dominar, a próxima etapa deve otimizar conversão e transferência.

## Limites
Esta etapa melhora a observabilidade, não promete aumento de FPS. Decodificação Intel Quick Sync exige backend compatível, driver, gerenciamento de superfícies e integração ao pipeline; isso não é implementado por apenas detectar a GPU. A compilação Rust e o teste físico precisam ser executados no ambiente de desenvolvimento/Surface Go.
