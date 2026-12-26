use std::collections::VecDeque;
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::sync::lock;

#[derive(Default)]
pub(crate) struct Connections {
    next: AtomicU64,
    open: Mutex<VecDeque<(u64, Arc<TcpStream>)>>,
}

pub(crate) struct Slot<'a> {
    owner: &'a Connections,
    id: u64,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        lock(&self.owner.open).retain(|(id, _)| *id != self.id);
    }
}

impl Connections {
    pub fn enter(&self, stream: &Arc<TcpStream>) -> Slot<'_> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        lock(&self.open).push_back((id, Arc::clone(stream)));
        Slot { owner: self, id }
    }

    pub fn close_oldest(&self) -> bool {
        let oldest = lock(&self.open).pop_front();
        oldest.is_some_and(|(_, stream)| {
            let _ = stream.shutdown(Shutdown::Both);
            true
        })
    }

    pub fn close_all(&self) {
        while self.close_oldest() {}
    }
}
