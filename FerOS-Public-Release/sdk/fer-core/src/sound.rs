//! Sons do sistema: exatamente os do Fer original (o estilo SNES fica só nas músicas do app Música). O núcleo só diz *qual* som tocar; quem toca é o driver de som do GUI.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Click,
    ToggleOn,
    ToggleOff,
    AppOpen,
    AppClose,
    Whoosh,
    Notify,
    Unlock,
    Lock,
    VolumeTick,
    Error,
    CloseAll,
    Connected,
    /// botão "Testar som" das Configurações
    Test,
    /// abertura do sistema
    Boot,
    WifiOff,
    DeviceOn,
    DeviceOff,
    BatteryLow,
    Charging,
    /// tirou o carregador da tomada
    ChargerOff,
    Reminder,
    Mail,
    Message,
}

impl Sound {
    pub const ALL: [Sound; 24] = [
        Sound::Click, Sound::ToggleOn, Sound::ToggleOff, Sound::AppOpen, Sound::AppClose, Sound::Whoosh, Sound::Notify, Sound::Unlock,
        Sound::Lock, Sound::VolumeTick, Sound::Error, Sound::CloseAll, Sound::Connected, Sound::Test, Sound::Boot, Sound::WifiOff,
        Sound::DeviceOn, Sound::DeviceOff, Sound::BatteryLow, Sound::Charging, Sound::ChargerOff, Sound::Reminder, Sound::Mail, Sound::Message,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Sound::Click => "clique",
            Sound::ToggleOn => "ligar",
            Sound::ToggleOff => "desligar",
            Sound::AppOpen => "abrir_app",
            Sound::AppClose => "fechar_app",
            Sound::Whoosh => "deslizar",
            Sound::Notify => "notificacao",
            Sound::Unlock => "desbloquear",
            Sound::Lock => "bloquear",
            Sound::VolumeTick => "volume",
            Sound::Error => "erro",
            Sound::CloseAll => "fechar_todos",
            Sound::Connected => "conectado",
            Sound::Test => "teste",
            Sound::Boot => "inicializacao",
            Sound::WifiOff => "wifi_desligado",
            Sound::DeviceOn => "dispositivo_conectado",
            Sound::DeviceOff => "dispositivo_removido",
            Sound::BatteryLow => "bateria_fraca",
            Sound::Charging => "carregando",
            Sound::ChargerOff => "carregador_removido",
            Sound::Reminder => "lembrete",
            Sound::Mail => "email",
            Sound::Message => "mensagem",
        }
    }

    /// Nome do arquivo (sem `.wav`) nas pastas de sons. Abrir/fechar app usam desbloquear/bloquear, como no original.
    pub fn file(self) -> &'static str {
        match self {
            Sound::Click => "click",
            Sound::ToggleOn => "toggle_on",
            Sound::ToggleOff => "toggle_off",
            Sound::AppOpen | Sound::Unlock => "unlock",
            Sound::AppClose | Sound::Lock => "lock",
            Sound::Whoosh => "whoosh",
            Sound::Notify => "notify",
            Sound::VolumeTick => "volume",
            Sound::Error => "error",
            Sound::CloseAll => "close_all",
            Sound::Connected => "connected",
            Sound::Test => "test",
            Sound::Boot => "boot",
            Sound::WifiOff => "wifi_off",
            Sound::DeviceOn => "device_on",
            Sound::BatteryLow => "battery_low",
            Sound::Charging => "charging",
            // o original não tem som de "tirou o carregador": usa o de dispositivo removido
            Sound::ChargerOff | Sound::DeviceOff => "device_off",
            Sound::Reminder => "reminder",
            Sound::Mail => "mail",
            Sound::Message => "message",
        }
    }
}
