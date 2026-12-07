/// Fixed-size record; message storage is supplied by the caller.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LogRecord {
    pub timestamp_ns: u64,
    pub level: u8,
    pub subsystem: u8,
    pub message_len: u16,
    pub message: [u8; 96],
}


impl Default for LogRecord {
    fn default() -> Self {
        Self {
            timestamp_ns: 0,
            level: 0,
            subsystem: 0,
            message_len: 0,
            message: [0; 96],
        }
    }
}

/// Simple single-threaded ring buffer. Synchronization must be provided by
/// the caller when used concurrently or from interrupt context.
pub struct RingBuffer<const N: usize> {
    records: [LogRecord; N],
    next: usize,
    len: usize,
}

impl<const N: usize> RingBuffer<N> {
    pub const fn new() -> Self {
        Self { records: [LogRecord {
            timestamp_ns: 0, level: 0, subsystem: 0,
            message_len: 0, message: [0; 96],
        }; N], next: 0, len: 0 }
    }

    pub fn push(&mut self, record: LogRecord) -> bool {
        if N == 0 { return false; }
        self.records[self.next] = record;
        self.next = (self.next + 1) % N;
        if self.len < N { self.len += 1; }
        true
    }

    pub const fn len(&self) -> usize { self.len }
    pub const fn is_empty(&self) -> bool { self.len == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ring_buffer_tracks_capacity() {
        let mut ring = RingBuffer::<2>::new();
        assert!(ring.push(LogRecord::default()));
        assert!(ring.push(LogRecord::default()));
        assert_eq!(ring.len(), 2);
        assert!(ring.push(LogRecord::default()));
        assert_eq!(ring.len(), 2);
    }
    #[test]
    fn zero_capacity_is_safe() {
        let mut ring = RingBuffer::<0>::new();
        assert!(!ring.push(LogRecord::default()));
    }
}
