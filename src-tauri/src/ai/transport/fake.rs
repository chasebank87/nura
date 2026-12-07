//! A transport that plays scripted replies, for tests. It never opens a connection.

use std::{
    collections::{BTreeSet, VecDeque},
    sync::Mutex,
};

use super::{Failure, Reply, Route, Transport};

/// One scripted reply.
pub enum Script {
    /// A status and the body's chunks. A 200 hands each chunk over; any other status returns them joined as
    /// the error body.
    Reply { status: u16, chunks: Vec<Vec<u8>>, retry_after: Option<u32> },
    /// A failure from Swift, such as a timeout.
    Fail(Failure),
}

impl Script {
    /// A 200 stream with one event per data value, then `[DONE]`.
    pub fn events(data: &[&str]) -> Self {
        let mut chunks: Vec<Vec<u8>> = data.iter().map(|d| format!("data: {d}\n\n").into_bytes()).collect();
        chunks.push(b"data: [DONE]\n\n".to_vec());
        Script::Reply { status: 200, chunks, retry_after: None }
    }

    /// A reply with this status and body in one chunk.
    pub fn body(status: u16, body: &str) -> Self {
        Script::Reply { status, chunks: vec![body.as_bytes().to_vec()], retry_after: None }
    }
}

/// What the fake was asked to send: method, path and body.
pub type Sent = (&'static str, &'static str, Vec<u8>);

#[derive(Default)]
pub struct Fake {
    scripts: Mutex<VecDeque<Script>>,
    sent: Mutex<Vec<Sent>>,
    cancelled: Mutex<BTreeSet<u64>>,
}

impl Fake {
    pub fn new(scripts: impl IntoIterator<Item = Script>) -> Self {
        Fake { scripts: Mutex::new(scripts.into_iter().collect()), ..Fake::default() }
    }

    pub fn push(&self, script: Script) {
        self.scripts.lock().unwrap().push_back(script);
    }

    pub fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }

    pub fn is_cancelled(&self, id: u64) -> bool {
        self.cancelled.lock().unwrap().contains(&id)
    }
}

impl Transport for Fake {
    fn send(&self, id: u64, route: Route, chunk: &mut dyn FnMut(&[u8])) -> Result<Reply, Failure> {
        self.sent.lock().unwrap().push((route.method(), route.path(), route.body().to_vec()));
        // With no script left, the network is down.
        let script = self.scripts.lock().unwrap().pop_front().unwrap_or(Script::Fail(Failure::Offline));
        let (status, chunks, retry_after) = match script {
            Script::Fail(failure) => return Err(failure),
            Script::Reply { status, chunks, retry_after } => (status, chunks, retry_after),
        };
        if status != 200 {
            return Ok(Reply { status, retry_after, error: chunks.concat() });
        }
        for bytes in chunks {
            // Like Swift: once a cancel returns, no chunk follows.
            if self.is_cancelled(id) {
                return Err(Failure::Cancelled);
            }
            chunk(&bytes);
        }
        if self.is_cancelled(id) {
            return Err(Failure::Cancelled);
        }
        Ok(Reply { status, retry_after, error: vec![] })
    }

    fn cancel(&self, id: u64) {
        self.cancelled.lock().unwrap().insert(id);
    }
}
