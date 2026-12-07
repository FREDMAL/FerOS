# FerOS C3.177 — vídeo parado no primeiro quadro: travas de segurança e diagnóstico

Base: C3.176. Relato do Surface Go: o som toca, mas a imagem fica no primeiro quadro.

## Alterações
- **Nó de saída de vídeo (media-svc) nunca segura o vídeo**: nenhum quadro espera mais de 400 ms além da antecedência,
  diga o relógio o que disser (um relógio errado era a forma mais provável de "só o 1º quadro": o 1º sai antes do
  relógio existir, os seguintes ficavam esperando um instante que não chegava). Seis descartes seguidos sem nenhuma
  entrega suspendem o descarte por 2 s (a GUI escolhe o quadro). Um erro na porta não derruba mais a thread de saída
  (se ela saísse, as superfícies presas nela nunca voltariam ao decodificador).
- **"Pular" não perde superfícies**: na C3.175/176 os quadros que estavam na fila do nó num pulo nunca voltavam.
- **Diagnóstico em arquivo**:
  - `/downloads/fermedia-diag.txt` (a cada 3 s com vídeo aberto, e ao fechar): motor (GPU ou software), conferência do
    1º quadro da GPU, troca para software e o motivo, superfícies livres/com a GUI, último relógio recebido, quadros
    entregues/descartados/na fila do nó, quantas vezes o relógio estava errado.
  - `/downloads/video-diag.txt` (GUI, a cada 3 s): quadros recebidos do motor, mostrados, último pts recebido e mostrado,
    relógio do player, fila de prontos, plano direto ou RGB.

## Para isolar no aparelho
1. Abra o vídeo, espere ~10 s e copie os dois arquivos acima.
2. Teste com `mediakit=0` numa linha de `/downloads/fermedia.txt` (desliga o nó de saída: quadros direto para a GUI, como
   antes da C3.175). Se o vídeo andar assim, o problema está no nó/relógio.
3. Teste com `rt=0` em `/downloads/som.cfg` (áudio alimentado pela interface, como antes).

## Validação desta sessão
- `cargo check` de media-svc, fer-gui, app-server, fer-demo; testes de host do mediakit, appserver e fermedia.
- Contratos C3.177, C3.176, C3.175 e anteriores.
- Não validado no Surface Go (a causa exata depende do diagnóstico do aparelho).
