//! Cargo specs of the crates the generated code can use, shared by the
//! model backend and the transports (whose signatures use the same types).

pub const CHRONO: &str =
    r#"{ version = "0.4", default-features = false, features = ["serde", "std"] }"#;
pub const UUID: &str = r#"{ version = "1", features = ["serde"] }"#;
pub const INDEXMAP: &str = r#"{ version = "2", features = ["serde"] }"#;
pub const TIME: &str = r#"{ version = "0.3", features = ["formatting", "parsing"] }"#;
