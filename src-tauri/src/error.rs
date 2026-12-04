use serde::Serialize;

/// Errors sent to the interface. They hold a code only, so no record value can leak through one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum AppError {
    AlreadyExists,
    NoVault,
    Locked,
    WeakPassphrase {
        reason: WeakReason,
    },
    WrongPassphrase {
        wait_seconds: u64,
    },
    Wait {
        wait_seconds: u64,
    },
    TouchUnavailable,
    TouchCancelled,
    TouchInvalidated,
    TouchFailed,
    Damaged,
    /// A field has a value the app refuses.
    Invalid {
        field: &'static str,
        reason: Reason,
    },
    NotFound,
    /// The record changed since it was read, or the change would break a uniqueness rule.
    Conflict,
    /// Other records depend on this one.
    InUse {
        count: u64,
    },
    NewerVersion,
    /// The record this one belongs to is in Trash.
    ParentInTrash,
    /// Another backup or restore is running, or another copy of the app has this vault.
    Busy,
    /// An export failed, and its unencrypted partial file could not be removed. The next unlock tries again.
    PartialLeft,
    /// A live record of this kind already takes the place of the one being restored.
    Duplicate {
        kind: &'static str,
    },
    FolderMissing,
    NoSpace {
        needed: u64,
    },
    Storage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WeakReason {
    TooShort,
    TooCommon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Required,
    TooLong,
    Format,
    Future,
    Negative,
    Order,
    NotAllowed,
}

pub fn invalid<T>(field: &'static str, reason: Reason) -> Result<T> {
    Err(AppError::Invalid { field, reason })
}

pub type Result<T> = std::result::Result<T, AppError>;

impl From<std::io::Error> for AppError {
    fn from(_: std::io::Error) -> Self {
        Self::Storage
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialized_errors_contain_only_codes_and_numbers() {
        let json = serde_json::to_string(&AppError::WrongPassphrase { wait_seconds: 2 }).unwrap();
        assert_eq!(json, r#"{"code":"wrong_passphrase","wait_seconds":2}"#);
        let secret = "synthetic-private-value";
        let error: AppError = std::io::Error::other(secret).into();
        assert!(!format!("{error:?}{}", serde_json::to_string(&error).unwrap()).contains(secret));
    }
}
