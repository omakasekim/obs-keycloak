//! A system that this program does not know: nothing is said about passwords, and the shield stays off.

pub struct Focus;

impl Focus {
    pub fn new() -> Self {
        Self
    }

    pub fn password(&mut self) -> bool {
        false
    }

    /// Whether the system has to be asked again and again.
    pub fn asks(&self) -> bool {
        false
    }

    pub fn how(&self) -> &'static str {
        "not noticed on this system"
    }
}

pub fn about() -> Option<String> {
    None
}
