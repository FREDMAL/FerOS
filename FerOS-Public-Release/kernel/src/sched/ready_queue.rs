use crate::proc::ThreadId;

/// Fila circular limitada; não aloca memória dinamicamente.
pub struct ReadyQueue<const N: usize> {
    entries: [Option<ThreadId>; N],
    head: usize,
    len: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueError {
    Full,
    Duplicate,
    NotFound,
}

impl<const N: usize> ReadyQueue<N> {
    pub const fn new() -> Self {
        Self {
            entries: [None; N],
            head: 0,
            len: 0,
        }
    }

    pub const fn capacity(&self) -> usize {
        N
    }

    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn contains(&self, id: ThreadId) -> bool {
        (0..self.len).any(|offset| {
            let index = (self.head + offset) % N.max(1);
            self.entries[index] == Some(id)
        })
    }

    pub fn push_back(&mut self, id: ThreadId) -> Result<(), QueueError> {
        if self.contains(id) {
            return Err(QueueError::Duplicate);
        }
        if self.len == N {
            return Err(QueueError::Full);
        }
        if N == 0 {
            return Err(QueueError::Full);
        }
        let tail = (self.head + self.len) % N;
        self.entries[tail] = Some(id);
        self.len += 1;
        Ok(())
    }

    pub fn pop_front(&mut self) -> Option<ThreadId> {
        if self.len == 0 || N == 0 {
            return None;
        }
        let id = self.entries[self.head].take();
        self.head = (self.head + 1) % N;
        self.len -= 1;
        id
    }

    pub fn remove(&mut self, id: ThreadId) -> Result<(), QueueError> {
        if N == 0 {
            return Err(QueueError::NotFound);
        }
        let mut found = false;
        let mut compacted = [None; N];
        let mut write_index = 0;
        for offset in 0..self.len {
            let index = (self.head + offset) % N;
            match self.entries[index] {
                Some(candidate) if candidate == id && !found => found = true,
                Some(candidate) => {
                    compacted[write_index] = Some(candidate);
                    write_index += 1;
                }
                None => {}
            }
        }
        if !found {
            return Err(QueueError::NotFound);
        }
        self.entries = compacted;
        self.head = 0;
        self.len = write_index;
        Ok(())
    }
}
