use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq, Hash)]
pub struct SessionId(pub String);

impl SessionId {
    pub fn new() -> Self {
        let uuid = Uuid::new_v4();
        let short_id = uuid.to_string().chars().take(8).collect();
        Self(short_id)
    }
}

impl Default for SessionId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

pub fn is_valid_session_id(id: &str) -> bool {
    id.len() == 8 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_session_id_format() {
        assert!(is_valid_session_id("01234567"));
        assert!(is_valid_session_id("89abcdef"));
        assert!(is_valid_session_id(&SessionId::new().0));

        assert!(!is_valid_session_id(""));
        assert!(!is_valid_session_id("2a63"));
        assert!(!is_valid_session_id("2a638ef"));
        assert!(!is_valid_session_id("2a638ef50"));
        assert!(!is_valid_session_id("2A638EF5"));
        assert!(!is_valid_session_id("2a638efg"));
        assert!(!is_valid_session_id("2a63-ef5"));
        assert!(!is_valid_session_id("日本語ab"));
    }
}
