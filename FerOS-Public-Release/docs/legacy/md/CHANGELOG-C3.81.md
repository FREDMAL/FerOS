# C3.81 — auditoria GPIO/ACPI do touchscreen

- Adicionado relatório `/downloads/acpi-gpio-c381.txt`.
- A varredura considera DSDT, SSDT e PSDT.
- Classifica descritores GpioInt como candidatos e mantém a associação com o ELAN como não comprovada até correlação do namespace/controlador/pino.
- Não habilita interrupções nem escreve em registradores.
- Preserva a cadência adaptativa e a recuperação do toque C3.80.
