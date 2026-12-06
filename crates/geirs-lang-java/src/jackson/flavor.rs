//! Jackson 3 (`tools.jackson`, the default) or Jackson 2
//! (`com.fasterxml.jackson`): the package prefixes and the few method
//! names that differ, so both variants come from one set of templates and
//! one generator. The annotations (`@JsonValue`, `@JsonCreator`) are
//! `com.fasterxml.jackson.annotation` in both.
//!
//! | | Jackson 3 | Jackson 2 |
//! |---|---|---|
//! | packages | `tools.jackson.core`, `tools.jackson.databind` | `com.fasterxml.jackson.core`, `com.fasterxml.jackson.databind` |
//! | Maven artifact | `tools.jackson.core:jackson-databind` (3.x) | `com.fasterxml.jackson.core:jackson-databind` (2.15+) |
//! | string nodes | `isString()`, `stringValue()`, `JsonNodeFactory.stringNode` | `isTextual()`, `textValue()`, `JsonNodeFactory.textNode` |
//! | errors | unchecked `JacksonException` | checked `IOException` / `JsonProcessingException` |
//! | mapper | `JsonMapper.builder()…build()` (immutable) | the same builder (since 2.10) |

use serde::Serialize;

use super::{JacksonMajor, JacksonOptions};

/// What differs between the Jackson versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Flavor {
    /// `3` or `2`.
    pub major: u8,
    /// `tools.jackson.core` / `com.fasterxml.jackson.core`.
    pub core: &'static str,
    /// `tools.jackson.databind` / `com.fasterxml.jackson.databind`.
    pub databind: &'static str,
    /// The `JsonNodeFactory` method making a string node.
    pub string_node: &'static str,
    /// The `JsonNode` predicate of string nodes.
    pub is_string: &'static str,
    /// The `JsonNode` accessor of a string node's value.
    pub string_value: &'static str,
}

impl Flavor {
    pub const V3: Flavor = Flavor {
        major: 3,
        core: "tools.jackson.core",
        databind: "tools.jackson.databind",
        string_node: "stringNode",
        is_string: "isString",
        string_value: "stringValue",
    };

    pub const V2: Flavor = Flavor {
        major: 2,
        core: "com.fasterxml.jackson.core",
        databind: "com.fasterxml.jackson.databind",
        string_node: "textNode",
        is_string: "isTextual",
        string_value: "textValue",
    };

    pub fn of(options: &JacksonOptions) -> Self {
        match options.jackson {
            JacksonMajor::V3 => Self::V3,
            JacksonMajor::V2 => Self::V2,
        }
    }

    /// The flavor of a target (its options table).
    pub fn of_cx(cx: &geirs_plugin::EmitCtx) -> Self {
        Self::of(&cx.options().unwrap_or_default())
    }

    /// `<databind>.JsonNode`.
    pub fn json_node(&self) -> String {
        format!("{}.JsonNode", self.databind)
    }

    /// `<databind>.node.ObjectNode`.
    pub fn object_node(&self) -> String {
        format!("{}.node.ObjectNode", self.databind)
    }

    /// `<core>.type.TypeReference`.
    pub fn type_reference(&self) -> String {
        format!("{}.type.TypeReference", self.core)
    }

    /// The Maven coordinates of `jackson-databind`.
    pub fn artifact(&self) -> &'static str {
        match self.major {
            3 => "tools.jackson.core:jackson-databind",
            _ => "com.fasterxml.jackson.core:jackson-databind",
        }
    }

    /// The `jackson-databind` version written when none is given.
    pub fn default_version(&self) -> &'static str {
        match self.major {
            3 => "3.2.4",
            _ => "2.22.4",
        }
    }

    /// `text` with the Jackson 2 package prefixes (`com.fasterxml.jackson.
    /// databind`, `….core`) replaced by this flavor's; the annotation
    /// package is the same in both and is kept. The test runners are
    /// written against Jackson 2 names and adapted with it.
    pub fn adapt(&self, text: &str) -> String {
        if self.major == 2 {
            return text.to_owned();
        }
        text.replace("com.fasterxml.jackson.databind.", "tools.jackson.databind.")
            .replace("com.fasterxml.jackson.core.", "tools.jackson.core.")
    }
}
