FerOS C3.119.1 — Home App Grid

A tela inicial segue a referência enviada: barra de pesquisa no topo, seguida diretamente pela grade de aplicativos. Os ícones existentes mantêm a ordem do catálogo. Para adicionar novos aplicativos, inclua cada entrada no final do array APPS em userland/fer-core/src/icons.rs; eles serão exibidos nas linhas inferiores.

A grade usa seis colunas na resolução de referência de 1017 px, ícones de até 80 px e rolagem vertical para acessar as linhas seguintes.

Build/testes Rust não executados nesta geração; rode `cargo test -p fer-core` e `make userland` no Fedora.
