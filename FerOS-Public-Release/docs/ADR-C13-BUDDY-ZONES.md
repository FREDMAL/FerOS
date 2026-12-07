# ADR C13 — Buddy allocator e zonas físicas

O PMM por bitmap permanece como descoberta e reserva inicial. O buddy recebe
intervalos utilizáveis e reservas explícitas, cria blocos que não atravessam
buracos e oferece alocação por ordem (`2^order` frames).

A classificação inicial possui DMA16 e DMA32. Como a identidade de bootstrap
é limitada a 1 GiB, o recorte DMA32 desta etapa também termina em 1 GiB.
A implementação não declara suporte a regiões acima desse limite.

O boot executa apenas um smoke test em janela limitada. A migração para pools
completos por zona depende de metadados escaláveis e de um mapa físico mais amplo.
