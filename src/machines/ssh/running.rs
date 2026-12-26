use std::process::Child;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// The connections in flight, so that leaving the screen ends them.
#[derive(Debug, Clone, Default)]
pub(crate) struct Running(Arc<Mutex<Connections>>);

#[derive(Debug, Default)]
struct Connections {
    stopped: bool,
    open: Vec<Connection>,
}

/// An `ssh` that both the thread it serves and the one that leaves can end.
#[derive(Debug, Clone)]
pub(super) struct Connection(Arc<Mutex<Child>>);

impl Running {
    pub(crate) fn stop(&self) {
        let mut connections = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        connections.stopped = true;
        for connection in connections.open.drain(..) {
            connection.end();
        }
    }

    pub(super) fn watch(&self, child: Child) -> Connection {
        let connection = Connection(Arc::new(Mutex::new(child)));
        let mut connections = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if connections.stopped {
            connection.end();
        } else {
            connections.open.push(connection.clone());
        }
        connection
    }

    pub(super) fn forget(&self, connection: &Connection) {
        let mut connections = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        connections
            .open
            .retain(|open| !Arc::ptr_eq(&open.0, &connection.0));
    }

    #[cfg(all(test, unix))]
    pub(super) fn is_idle(&self) -> bool {
        let connections = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        connections.open.is_empty()
    }
}

impl Connection {
    pub(super) fn end(&self) {
        _ = self.0.lock().unwrap_or_else(PoisonError::into_inner).kill();
    }

    /// Its exit code once it has ended, which it is made to at the limit.
    /// Looked at now and then: one long `wait` would hold the lock that
    /// leaving the screen needs.
    pub(super) fn exit_code(&self, limit: Duration) -> Option<i32> {
        let started = Instant::now();
        loop {
            let ended = self
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .try_wait();
            match ended {
                Ok(Some(status)) => return status.code(),
                Ok(None) => thread::sleep(Duration::from_millis(5)),
                Err(_) => return None,
            }
            if started.elapsed() > limit {
                self.end();
            }
        }
    }
}
