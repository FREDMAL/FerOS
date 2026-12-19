//! C25: acordar a interface na hora. Com a tela apagada ela dorme 250 ms por volta (1 s no sono profundo); quem tem
//! um evento que não pode esperar (o botão liga/desliga) a acorda.
//! C27: pela VOLTA dela (`svc_protocol::K_ACORDA`), onde ela espera; antes era a porta "gui-acorda".
use crate::{app_protocol, rodovia, svc_protocol::K_ACORDA};

pub struct GuiWake { pub pokes: u32 }
impl GuiWake {
    pub const fn new() -> GuiWake { GuiWake { pokes: 0 } }
    /// Acorda a interface (nunca espera; volta cheia = ela já tem o que a acorde). `true` se o aviso foi.
    pub fn poke(&mut self, _now: u64) -> bool {
        if rodovia::avisar(app_protocol::parent_endpoint(), K_ACORDA, &[]) >= 0 { self.pokes += 1; true } else { false }
    }
}
