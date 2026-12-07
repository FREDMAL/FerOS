#![no_std]
//! Formato inicial de mensagens IPC. Payloads são bytes; não transportar
//! ponteiros ou referências Rust entre processos ou arquiteturas.

pub const IPC_PROTOCOL_MAJOR: u16 = 1;
pub const IPC_PROTOCOL_MINOR: u16 = 0;
pub const IPC_MAX_INLINE_PAYLOAD: u32 = 4096;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MessageHeader {
    pub message_id: u32,
    pub flags: u32,
    pub payload_len: u32,
    pub sequence: u32,
}

impl MessageHeader {
    pub const fn is_payload_length_valid(&self) -> bool {
        self.payload_len <= IPC_MAX_INLINE_PAYLOAD
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EndpointId(pub u64);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IpcResult {
    pub status: u32,
    pub transferred: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn message_header_is_16_bytes() {
        assert_eq!(core::mem::size_of::<MessageHeader>(), 16);
    }
    #[test]
    fn payload_limit_is_enforced_by_contract() {
        let good = MessageHeader { payload_len: IPC_MAX_INLINE_PAYLOAD, ..Default::default() };
        let bad = MessageHeader { payload_len: IPC_MAX_INLINE_PAYLOAD + 1, ..Default::default() };
        assert!(good.is_payload_length_valid());
        assert!(!bad.is_payload_length_valid());
    }
}
