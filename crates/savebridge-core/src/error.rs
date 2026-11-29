//! Deterministic, documented error codes (never bare exceptions), emitted as
//! structured JSON: `{"error": CODE, "severity", "message", "context", "suggestion"}`.

use crate::json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Severity {
    Fatal,
    Error,
    Warning,
    Info,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Fatal => "fatal",
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
}

macro_rules! codes {
    ($( $name:ident => ($sev:ident, $msg:expr, $fix:expr) ),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[allow(non_camel_case_types)]
        pub enum Code { $( $name ),* }

        impl Code {
            pub const ALL: &'static [Code] = &[ $( Code::$name ),* ];
            pub fn as_str(self) -> &'static str {
                match self { $( Code::$name => stringify!($name) ),* }
            }
            pub fn severity(self) -> Severity {
                match self { $( Code::$name => Severity::$sev ),* }
            }
            /// Default English text; the UI localizes by code.
            pub fn message(self) -> &'static str {
                match self { $( Code::$name => $msg ),* }
            }
            pub fn suggestion(self) -> &'static str {
                match self { $( Code::$name => $fix ),* }
            }
            pub fn parse(s: &str) -> Option<Code> {
                match s { $( stringify!($name) => Some(Code::$name), )* _ => None }
            }
        }
    };
}

codes! {
    // detection and input
    NOT_FOUND => (Fatal, "The path does not exist.", "Check the path and try again."),
    FORMAT_UNKNOWN => (Fatal, "No supported save layout was recognized here.", "Pick the folder that directly holds the save (for example the one with containers.index or sce_sys)."),
    FORMAT_AMBIGUOUS => (Error, "More than one save layout matches this folder.", "Choose the layout explicitly."),
    FORMAT_MISMATCH => (Fatal, "The folder is not in the layout that was asked for.", "Let SaveBridge detect the layout, or pick the right one."),
    IO_ERROR => (Fatal, "A file could not be read or written.", "Check that the drive is connected and not read-only, and that no other program holds the file."),
    INVALID_ARGUMENT => (Fatal, "An option has an invalid value.", "See `savebridge help` for the accepted values."),
    UNSUPPORTED => (Fatal, "This operation is not supported for this layout.", "See docs/FORMATS.md for what each layout supports."),
    MANIFEST_INVALID => (Error, "A container's manifest is missing or does not parse.", "The runtime skips this version; an older readable version, if any, is used."),
    BLOB_MISSING => (Error, "A blob named by the container's manifest is missing.", "The container is incomplete; restore it from a backup."),
    FOLDER_NAME_MISMATCH => (Warning, "The container's folder name is not the one its name maps to, so the game can list it but not open it.", "Convert it again with SaveBridge to put it in the right folder."),
    // PlayStation metadata
    PARAM_SFO_MISSING => (Error, "sce_sys/param.sfo is missing.", "Export the save again with its sce_sys folder."),
    PARAM_SFO_INVALID => (Error, "sce_sys/param.sfo is malformed.", "Export the save again; SaveBridge can also synthesize a descriptor when writing."),
    PARAM_JSON_INVALID => (Error, "param.json is missing its category or is malformed.", "Export the save again, or let SaveBridge synthesize a descriptor."),
    KEYSTONE_MISSING => (Warning, "sce_sys/keystone was not found.", "Exports from a save manager normally include sce_sys/keystone; a save restored by dummy injection keeps the target console's own."),
    KEYSTONE_INVALID => (Error, "The keystone is not a 96-byte keystone file.", "Re-export the save from the console."),
    KEYSTONE_TYPE_MISMATCH => (Warning, "The keystone type is neither 2 (PS4) nor 3 (PS5).", "Re-export the save from the console."),
    KEYSTONE_DIGEST_MISMATCH => (Fatal, "The keystone's own HMAC (at 0x40) does not verify.", "The save is tampered or truncated, or the keystone key is wrong. Re-export it from the console."),
    PASSCODE_DIGEST_MISMATCH => (Error, "The keystone's passcode fingerprint (at 0x20) does not match the passcode given.", "The save is bound to a different application passcode."),
    SEALED_KEY_INVALID => (Fatal, "The sealed key file is not a 96-byte pfsSKKey.", "Copy the <dir>.bin that sits next to the sdimg_ image."),
    SEALED_KEY_HMAC_MISMATCH => (Fatal, "The sealed key's SHA-256 HMAC does not verify with the sign key given.", "The sealed-key keys belong to another console or firmware key set."),
    MISSING_CRYPTO_VAULT => (Fatal, "The decryption key for this encrypted save image is missing.", "Export a decrypted save with a save manager on the console, or provide crypto_vault.bin / keys in the Key Manager."),
    KEYS_MISSING => (Error, "A key this check needs was not provided.", "Load your own console's keys in the Key Manager. SaveBridge never ships keys."),
    PFS_HEADER_INVALID => (Fatal, "This is not a PFS image (bad version or format number).", "Check that the file is the sdimg_ image."),
    PFS_BLOCKSZ_INVALID => (Fatal, "The PFS block size is not a power of two between 4 KiB and 32 MiB.", "The image is damaged or not a save image."),
    PFS_DECRYPT_FAILED => (Fatal, "Decrypting the PFS image gave no valid file system.", "The key is wrong for this image, or the image is damaged."),
    PFS_UNSUPPORTED => (Fatal, "This PFS image uses a feature SaveBridge does not read yet.", "Export a decrypted save folder with a save manager instead."),
    PSID_HMAC_MISMATCH => (Warning, "psid_hmac does not match this console's OpenPSID.", "A save manager on the target console re-signs this when it injects the save."),
    // Xbox
    WGS_INDEX_CORRUPT => (Error, "containers.index could not be read.", "SaveBridge falls back to scanning the container folders; to write, let the game or Xbox app rebuild the store."),
    WGS_MANIFEST_MISSING => (Error, "A container's container.N manifest is missing.", "Let the Xbox app finish syncing, then try again."),
    WGS_BLOB_MISSING => (Error, "A blob file named by a manifest is missing.", "Let the Xbox app finish syncing, then try again."),
    WGS_SYNC_IN_FLIGHT => (Error, "A sync is in flight: the manifest names two different blob files.", "Wait for the Xbox app to finish syncing."),
    WGS_CONFLICT => (Fatal, "The store has an unresolved sync conflict.", "Open the game once and resolve the cloud-save conflict first."),
    WGS_STATE_INVALID => (Error, "A container has an unknown or damaged state.", "Let the Xbox app repair the store, or restore a backup."),
    WGS_STORE_CHANGED => (Fatal, "The store changed on disk while SaveBridge was writing.", "Close the game and the Xbox app, then try again."),
    CONTAINER_NAME_INVALID => (Warning, "The container name breaks XGameSave's naming rule, so the game cannot open it by that name.", "Map it to a valid name: letters, digits, '_' and '/' in the path part, plus '.' and '-' in the file part."),
    BLOB_NAME_INVALID => (Warning, "A blob name is too long or empty for the target.", "Map the blob to a shorter name."),
    NAME_COLLISION => (Error, "Two names map to the same file on a case-insensitive file system.", "Map one of them to another name."),
    BLOB_SIZE_EXCEEDED => (Warning, "A container is larger than XGameSave's 16 MB per-update limit.", "The game could not have written it in one update; it may still read it. Split or compress the data if the title refuses it."),
    QUOTA_EXCEEDED => (Warning, "The provider holds more than the 256 MB default quota.", "Remove other containers, or expect the game to report the storage as full."),
    // mapping and conversion
    TITLE_ID_MISMATCH => (Warning, "Source and target title IDs differ.", "Confirm the cross-title mapping: the game decides whether it accepts the save."),
    CROSS_PLATFORM_UNVERIFIED => (Warning, "No one has verified that this game's other-platform build accepts these payloads.", "Keep the backup SaveBridge makes, and test the save in the target before relying on it."),
    TARGET_EXISTS => (Error, "The target already holds a save with this name.", "Confirm overwriting; SaveBridge backs up what it replaces."),
    TARGET_NOT_FOUND => (Error, "The target's save folder was not found.", "Start the game once in the compatibility layer so it creates its save folder, or choose the folder."),
    TARGET_BUSY => (Error, "Another conversion is writing to this save folder.", "Wait for it to finish, then try again."),
    TARGET_IN_USE => (Error, "A file in the target is open in another program, usually the game.", "Close the game (and any editor or sync tool using the save), then try again."),
    WRITE_RECOVERED => (Warning, "An earlier conversion here was cut off part-way (a crash or power cut); SaveBridge put the previous save back first.", "Nothing to do; the save is as it was before that conversion."),
    CLOUD_PLACEHOLDER => (Warning, "Some files are online-only (OneDrive or another cloud folder), so they are not on this PC yet.", "Windows downloads them when SaveBridge reads them; if this PC may be offline, make the folder available offline first."),
    VERIFY_MISMATCH => (Fatal, "Reading the written save back did not give the same data.", "Nothing was lost: the backup holds the previous state. Report this with the conversion log."),
    SBIF_INVALID => (Fatal, "The SBIF file is damaged.", "Export the save to SBIF again."),
    SBIF_VERSION_UNSUPPORTED => (Fatal, "The SBIF file was written by a newer SaveBridge.", "Update SaveBridge."),
    PROFILE_INVALID => (Warning, "A game profile in your profiles folder could not be read and was skipped.", "Fix or remove the file; docs/PROFILES.md describes the format, and `savebridge profiles check` points at the problem."),
    INTERNAL => (Fatal, "SaveBridge hit an internal error and stopped this step safely.", "Nothing was replaced. Please report it with the log; the rest of the app keeps working."),
    // GTA VI payloads (read-only recognizers)
    PAYLOAD_PACKED => (Info, "This payload is packed or encrypted; it is moved as is and not decoded.", "Nothing to do."),
    PAYLOAD_MALFORMED => (Warning, "A recognized payload's header is inconsistent.", "Check the file; it may be truncated."),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SbError {
    pub code: Code,
    pub severity: Severity,
    pub message: String,
    pub context: Value,
    pub suggestion: String,
}

impl SbError {
    pub fn new(code: Code, message: impl Into<String>) -> SbError {
        SbError {
            code,
            severity: code.severity(),
            message: message.into(),
            context: Value::obj(),
            suggestion: code.suggestion().to_string(),
        }
    }

    /// The code's own default message.
    pub fn code(code: Code) -> SbError {
        SbError::new(code, code.message())
    }

    pub fn ctx(mut self, key: &str, v: impl Into<Value>) -> SbError {
        self.context.set(key, v);
        self
    }

    pub fn severity(mut self, s: Severity) -> SbError {
        self.severity = s;
        self
    }

    pub fn to_json(&self) -> Value {
        Value::obj()
            .with("error", self.code.as_str())
            .with("severity", self.severity.as_str())
            .with("message", self.message.as_str())
            .with("context", self.context.clone())
            .with("suggestion", self.suggestion.as_str())
    }

    pub fn io(e: std::io::Error, path: &std::path::Path) -> SbError {
        let code = if e.kind() == std::io::ErrorKind::NotFound { Code::NOT_FOUND } else { Code::IO_ERROR };
        SbError::new(code, format!("{}: {e}", path.display())).ctx("path", path.display().to_string())
    }
}

impl std::fmt::Display for SbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for SbError {}

impl From<std::io::Error> for SbError {
    fn from(e: std::io::Error) -> Self {
        let code = if e.kind() == std::io::ErrorKind::NotFound { Code::NOT_FOUND } else { Code::IO_ERROR };
        SbError::new(code, e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, SbError>;

/// Shorthand: `Err(sb(Code::X, "..."))`.
pub fn sb(code: Code, msg: impl Into<String>) -> SbError {
    SbError::new(code, msg)
}

/// A non-fatal finding collected while reading or writing.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub code: Code,
    pub severity: Severity,
    pub message: String,
    pub context: Value,
}

impl Note {
    /// A note with the code's own default message.
    pub fn code_note(code: Code) -> Note {
        Note::new(code, code.message())
    }
    pub fn new(code: Code, message: impl Into<String>) -> Note {
        Note { code, severity: code.severity(), message: message.into(), context: Value::obj() }
    }
    pub fn ctx(mut self, key: &str, v: impl Into<Value>) -> Note {
        self.context.set(key, v);
        self
    }
    pub fn severity(mut self, s: Severity) -> Note {
        self.severity = s;
        self
    }
    pub fn to_json(&self) -> Value {
        Value::obj()
            .with("code", self.code.as_str())
            .with("severity", self.severity.as_str())
            .with("message", self.message.as_str())
            .with("context", self.context.clone())
            .with("suggestion", self.code.suggestion())
    }
}

impl From<SbError> for Note {
    fn from(e: SbError) -> Note {
        Note { code: e.code, severity: e.severity, message: e.message, context: e.context }
    }
}

/// Every code with its defaults, for `savebridge errors` and the UI.
pub fn catalog() -> Value {
    Value::Arr(
        Code::ALL
            .iter()
            .map(|c| {
                Value::obj()
                    .with("code", c.as_str())
                    .with("severity", c.severity().as_str())
                    .with("message", c.message())
                    .with("suggestion", c.suggestion())
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_serialize() {
        for c in Code::ALL {
            assert_eq!(Code::parse(c.as_str()), Some(*c));
            assert!(!c.message().is_empty() && !c.suggestion().is_empty());
        }
        let e = SbError::code(Code::KEYSTONE_DIGEST_MISMATCH).ctx("offset", "0x40");
        let j = e.to_json();
        assert_eq!(j.str_or("error", ""), "KEYSTONE_DIGEST_MISMATCH");
        assert_eq!(j.str_or("severity", ""), "fatal");
        assert_eq!(j.pointer("context/offset").and_then(Value::as_str), Some("0x40"));
    }
}
