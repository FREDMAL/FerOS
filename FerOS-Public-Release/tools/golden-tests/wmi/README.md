# Vetores dourados do WMI-TLV (QCA6174)

`golden.c` monta comandos e eventos WMI-TLV com as **structs reais** do ath10k (Linux 6.12) e imprime
`system/drivers/network/athcore/src/golden_wmi.rs`, que os testes do `athcore::wmi` comparam byte a byte com os codificadores Rust.

Para regenerar (precisa dos cabeçalhos do ath10k do kernel 6.12, sem os `#include`):

    curl -O https://raw.githubusercontent.com/torvalds/linux/v6.12/drivers/net/wireless/ath/ath10k/wmi.h
    curl -O https://raw.githubusercontent.com/torvalds/linux/v6.12/drivers/net/wireless/ath/ath10k/wmi-tlv.h
    curl -O https://raw.githubusercontent.com/torvalds/linux/v6.12/drivers/net/wireless/ath/ath10k/wmi-tlv.c
    grep -v '^#include' wmi.h > wmi_ni.h; grep -v '^#include' wmi-tlv.h > wmitlv_ni.h
    sed -n 1244,1253p wmi-tlv.c > abi.h
    gcc -o golden golden.c && ./golden > ../../userland/athcore/src/golden_wmi.rs
