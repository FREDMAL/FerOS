# C3.119.1 — Home App Grid

- Grade de aplicativos reposicionada para começar logo abaixo da barra de pesquisa, conforme a referência visual.
- Grade compactada para ícones de até 80 px e espaçamento vertical de aproximadamente 115 px na escala 1x.
- Mantida a ordem explícita do catálogo `APPS`; novos aplicativos devem ser adicionados ao final da lista para aparecerem nas linhas inferiores.
- Área de recorte e cálculo de rolagem passam a usar o mesmo início da grade.
- Adicionado teste para posição inicial da grade e preservação da ordem do catálogo.

Validação: integridade do pacote ZIP; compilação Rust deve ser confirmada no ambiente Fedora do projeto.
