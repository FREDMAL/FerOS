# Modelo de capabilities — C2

Capabilities são identificadores opacos de 64 bits. O valor zero é inválido.
A posse de um identificador não concede direitos por si só: o kernel deve
validar o identificador, o objeto associado e a máscara de direitos em cada
operação.

Direitos definidos nesta versão:
- READ, WRITE, EXECUTE
- DUPLICATE, TRANSFER
- WAIT, SIGNAL
- MAP, CONTROL

Bits desconhecidos devem ser rejeitados na validação. A redução de direitos é
permitida; a ampliação exige uma operação autorizada pelo kernel.
