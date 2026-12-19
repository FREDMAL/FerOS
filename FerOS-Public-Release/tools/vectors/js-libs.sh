#!/bin/sh
# C28: bibliotecas de JavaScript de verdade para o teste lado a lado (árvore x bytecode) do jscore.
#   sh tools/vectors/js-libs.sh /tmp/jslibs && JS_LIBS=/tmp/jslibs cargo test --release -p jscore --test bibliotecas -- --ignored --nocapture
set -e
D=${1:-/tmp/jslibs}
mkdir -p "$D" && cd "$D"
for p in jquery@3.7.1 lodash@4.17.21 underscore@1.13.6 preact@10.19.3 alpinejs@3.13.3 vue@3.4.15 moment@2.30.1 d3@7.8.5 react@18.2.0 handlebars@4.7.8 dayjs@1.11.10 chart.js@4.4.1 immutable@4.3.4 rxjs@7.8.1; do
  f=$(npm pack "$p" --silent)
  mkdir -p "${f%.tgz}" && tar xzf "$f" -C "${f%.tgz}"
done
