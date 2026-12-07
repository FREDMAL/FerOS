//! Musicas: as 10 do shell original (WAV PCM, copiadas sem alteracao) + 5 em estilo SNES geradas por tools/generators/gen-musicas-snes.py. Gerado a partir de musicas/Artista/Album/NN - Titulo.wav.
pub static TRACKS: [(&str, &str, &str, &[u8]); 15] = [
    ("Chuva e Trovão", "Tempestade de Verão", "Chuva leve", include_bytes!("../assets/musicas/00.wav")),
    ("Chuva e Trovão", "Tempestade de Verão", "Chuva forte no telhado", include_bytes!("../assets/musicas/01.wav")),
    ("Chuva e Trovão", "Tempestade de Verão", "Trovão distante", include_bytes!("../assets/musicas/02.wav")),
    ("Chuva e Trovão", "Tempestade de Verão", "Tempestade", include_bytes!("../assets/musicas/03.wav")),
    ("Elementos", "Mar e Vento", "Ondas na praia", include_bytes!("../assets/musicas/04.wav")),
    ("Elementos", "Mar e Vento", "Vento forte", include_bytes!("../assets/musicas/05.wav")),
    ("Floresta Viva", "Manhã na Mata", "Pássaros ao amanhecer", include_bytes!("../assets/musicas/06.wav")),
    ("Floresta Viva", "Manhã na Mata", "Vento nas árvores", include_bytes!("../assets/musicas/07.wav")),
    ("Floresta Viva", "Manhã na Mata", "Rio corrente", include_bytes!("../assets/musicas/08.wav")),
    ("Floresta Viva", "Manhã na Mata", "Grilos da noite", include_bytes!("../assets/musicas/09.wav")),
    ("Fer 16-bit", "Aventuras em 16 bits", "Campos Verdes", include_bytes!("../assets/musicas/10.wav")),
    ("Fer 16-bit", "Aventuras em 16 bits", "Vila ao Entardecer", include_bytes!("../assets/musicas/11.wav")),
    ("Fer 16-bit", "Aventuras em 16 bits", "Caverna de Cristal", include_bytes!("../assets/musicas/12.wav")),
    ("Fer 16-bit", "Aventuras em 16 bits", "Castelo nas Nuvens", include_bytes!("../assets/musicas/13.wav")),
    ("Fer 16-bit", "Aventuras em 16 bits", "Luar no Lago", include_bytes!("../assets/musicas/14.wav")),
];
