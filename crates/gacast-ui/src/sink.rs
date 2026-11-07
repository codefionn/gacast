//! Where clicks go.

use std::cell::RefCell;
use std::rc::Rc;

use gacast_core::Command;

/// Receives the commands a click produces, after `Core::dispatch` applied its
/// local part. The app forwards them to the adapters. It must not block.
pub trait CommandSink {
    fn dispatch(&self, command: Command);
}

/// A sink that remembers every command. Used by tests and scenarios.
#[derive(Clone, Default)]
pub struct RecordingSink {
    log: Rc<RefCell<Vec<Command>>>,
}

impl RecordingSink {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every command received so far, oldest first.
    pub fn commands(&self) -> Vec<Command> {
        self.log.borrow().clone()
    }

    /// Forgets what was received.
    pub fn clear(&self) {
        self.log.borrow_mut().clear();
    }
}

impl CommandSink for RecordingSink {
    fn dispatch(&self, command: Command) {
        self.log.borrow_mut().push(command);
    }
}
