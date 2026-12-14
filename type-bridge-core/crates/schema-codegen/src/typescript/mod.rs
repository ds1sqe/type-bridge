use type_bridge_contract::error_code::ErrorCode;
mod render;
mod reserved;

use type_bridge_contract::diagnostic::Diagnostic;
use type_bridge_contract::projection::{
    BindingTarget, CodeResourceDigest, ProjectionConfig, ProjectionHandler, RuntimeProjection,
};
use type_bridge_schema::{ResolvedSchema, VerifiedSchemaAuthority};

use crate::{GeneratedPackage, embedded_authority, refuse_vector_signatures};

const PACKAGE_JSON: &[u8] = include_bytes!("package.json");
const RUNTIME_SOURCE: &[u8] = include_bytes!("runtime.ts");
const TSCONFIG_JSON: &[u8] = include_bytes!("tsconfig.json");

const PACKAGE_JSON_ID: &str = "typebridge.generator.typescript.package-json";
const RUNTIME_SOURCE_ID: &str = "typebridge.generator.typescript.runtime-source";
const TSCONFIG_JSON_ID: &str = "typebridge.generator.typescript.tsconfig-json";

/// TypeScript emitter with one native runtime evidence ledger.
#[derive(Clone, Copy, Debug, Default)]
pub struct TypeScriptEmitter;

impl TypeScriptEmitter {
    /// Construct the emitter.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Return the native projection-handler evidence.
    #[must_use]
    pub fn generator_handlers(&self) -> Vec<ProjectionHandler> {
        vec![ProjectionHandler::typescript_v2()]
    }

    /// Return the same native handler evidence for every resolved schema.
    #[must_use]
    pub fn generator_handlers_for(&self, _schema: &ResolvedSchema) -> Vec<ProjectionHandler> {
        self.generator_handlers()
    }

    /// Hash every fixed native resource consumed by emission.
    pub fn code_resources(&self) -> Result<Vec<CodeResourceDigest>, Diagnostic> {
        self.runtime_resources()
    }

    /// Hash the same fixed native resources for every resolved schema.
    pub fn code_resources_for(
        &self,
        _schema: &ResolvedSchema,
    ) -> Result<Vec<CodeResourceDigest>, Diagnostic> {
        self.runtime_resources()
    }

    fn runtime_resources(&self) -> Result<Vec<CodeResourceDigest>, Diagnostic> {
        let mut resources = vec![
            CodeResourceDigest::from_bytes(PACKAGE_JSON_ID, PACKAGE_JSON)?,
            CodeResourceDigest::from_bytes(RUNTIME_SOURCE_ID, RUNTIME_SOURCE)?,
            CodeResourceDigest::from_bytes(TSCONFIG_JSON_ID, TSCONFIG_JSON)?,
        ];
        resources.sort_by(|left, right| left.id().cmp(right.id()));
        Ok(resources)
    }

    /// Emit one deterministic ESM package bound to exact verified schema authority.
    pub fn emit(
        &self,
        projection: &RuntimeProjection,
        authority: &VerifiedSchemaAuthority,
    ) -> Result<GeneratedPackage, Diagnostic> {
        let handlers = self.generator_handlers();
        let resources = self.runtime_resources()?;
        if projection.target() != BindingTarget::TypeScript
            || projection.config().typescript_naming_policy()
                != ProjectionConfig::typescript().typescript_naming_policy()
            || projection.generator_handlers() != handlers
            || projection.code_resources() != resources
        {
            return Err(Diagnostic::new(
                ErrorCode::TYPESCRIPT_EMITTER_EVIDENCE_MISMATCH,
                "projection target, handler, or resource evidence does not match this emitter",
            ));
        }
        refuse_vector_signatures(projection)?;
        let authority = embedded_authority(projection, authority)?;
        render::render(
            projection,
            &authority,
            RUNTIME_SOURCE,
            PACKAGE_JSON,
            TSCONFIG_JSON,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest as _, Sha256};

    #[test]
    fn native_runtime_source_is_byte_exact() {
        let resource = CodeResourceDigest::from_bytes(RUNTIME_SOURCE_ID, RUNTIME_SOURCE).unwrap();
        if let Some(output) = std::env::var_os("TYPE_BRIDGE_TYPESCRIPT_RUNTIME_CHECKPOINT_OUTPUT") {
            use std::io::Write as _;
            let mut destination = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output)
                .unwrap();
            let checkpoint = serde_json::json!({
                "length": RUNTIME_SOURCE.len(),
                "sha256": format!("{:x}", Sha256::digest(RUNTIME_SOURCE)),
                "resource_fingerprint": resource.content_fingerprint().digest().to_hex(),
            });
            destination
                .write_all(&type_bridge_contract::codec::to_canonical_json(&checkpoint).unwrap())
                .unwrap();
            return;
        }
        assert_eq!(RUNTIME_SOURCE.len(), 68_597);
        assert_eq!(
            format!("{:x}", Sha256::digest(RUNTIME_SOURCE)),
            "8d9d46ca07598797d97f7d8501a5737aaaa3f82e89763b1c061655f276b4db3a"
        );
        assert_eq!(
            resource.content_fingerprint().digest().to_hex(),
            "38f117184794cfb7ea0dfebe06281ba20724295585251a1a7586e3001e0a21ee"
        );
    }

    /// A native object refuses by throwing an `Error` whose message is the
    /// core's error JSON; only a lowering wrapper (`coreCall`, the manager
    /// wrapper, `explained`) turns it into a `TypeBridgeError`, so every
    /// method call on a native receiver runs inside one.
    #[test]
    fn native_calls_raise_type_bridge_errors() {
        // The native session, its bindings and query handles, and the module.
        const RECEIVERS: &[&str] = &["handle.", "binding.", "#session.", "native.", "#native."];
        const WRAPPERS: &[&str] = &["coreCall(", "projectedManagerNativeCall(", "explained("];
        let source = std::str::from_utf8(RUNTIME_SOURCE).unwrap();
        // Whether `at` lies inside a wrapper's parentheses.
        let wrapped = |at: usize| {
            WRAPPERS.iter().any(|wrapper| {
                source[..at].match_indices(wrapper).any(|(start, _)| {
                    let open = start + wrapper.len() - 1;
                    let mut depth = 0usize;
                    for (offset, c) in source[open..].char_indices() {
                        match c {
                            '(' => depth += 1,
                            ')' => {
                                depth -= 1;
                                if depth == 0 {
                                    return open + offset > at;
                                }
                            }
                            _ => {}
                        }
                    }
                    false
                })
            })
        };
        let mut unwrapped = Vec::new();
        for receiver in RECEIVERS {
            for (index, _) in source.match_indices(receiver) {
                let before = source[..index].chars().next_back();
                // `x.handle.f(` and a bare `handle.f(`, not `somehandle.f(`.
                if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '#') {
                    continue;
                }
                let rest = &source[index + receiver.len()..];
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                if name.is_empty() || !rest[name.len()..].starts_with('(') || wrapped(index) {
                    continue;
                }
                let number = source[..index].matches('\n').count() + 1;
                unwrapped.push(format!("{number}: {receiver}{name}("));
            }
        }
        unwrapped.sort();
        assert!(
            unwrapped.is_empty(),
            "native calls outside a lowering wrapper: {unwrapped:?}"
        );
    }

    /// A refusal is a `TypeBridgeError` with a table code (`tableError`) or,
    /// for an ill-typed argument, a `TypeError`; no other builtin error is
    /// thrown.
    #[test]
    fn runtime_throws_type_errors_or_table_codes() {
        let source = std::str::from_utf8(RUNTIME_SOURCE).unwrap();
        let builtin = [
            "new Error(",
            "new RangeError(",
            "new SyntaxError(",
            "new ReferenceError(",
            "new EvalError(",
            "new URIError(",
        ];
        let found: Vec<String> = source
            .lines()
            .enumerate()
            .filter(|(_, line)| builtin.iter().any(|name| line.contains(name)))
            .map(|(number, line)| format!("{}: {}", number + 1, line.trim()))
            .collect();
        assert!(found.is_empty(), "builtin errors thrown: {found:?}");
    }

    #[test]
    fn ordered_runtime_source_installs_whole_create_validation() {
        let source = std::str::from_utf8(RUNTIME_SOURCE).unwrap().to_owned();

        assert!(source.contains("export function defineModel<"));
        assert!(source.contains("export class DirectConnectionPolicy"));
        assert!(source.contains("readonly #password: string;"));
        assert!(source.contains("DirectConnectionPolicy([REDACTED])"));
        assert!(source.contains("projection.connectDirect({"));
        // The base runtime imports the structured-error wrapper once.
        assert_eq!(source.matches("  projectedManagerNativeCall,\n").count(), 1);
        assert!(source.contains("function canonicalOrderedTemporalIso(iso: string): string"));
        assert!(source.contains("function lowerProjectedValue(value: unknown): ProjectedWire"));
        assert!(source.contains("JSON.stringify(lowerProjectedValue(result))"));
        assert!(source.contains("JSON.stringify(scalarToWire(definition.valueType, input))"));
        assert!(source.contains("const attributeTypeKeys = new Map<string, string>()"));
        assert!(
            source.contains("attributeTypeKeys.set(JSON.stringify(label), definition.typeKey)")
        );
        assert!(source.contains("Object.getOwnPropertyDescriptors(original)"));
        assert!(source.contains("requireProjection().validateCreateJson("));
        assert!(source.contains("descriptors[HYDRATE_COMPLETE_BRAND]"));
        assert!(source.contains("requireProjection().validateHydratedAttributeValueJson("));
        assert!(source.contains("requireProjection().validateThingJson("));
        assert!(source.contains("rejectGeneratedTokenPackageMismatch("));
        // No 2.x surface is left: managers, the query session, plan recording.
        for legacy in [
            "manager",
            "QuerySession",
            "ExchangeConnection",
            "planFieldToken",
            "projectedBatchMaterializer",
            "@type-bridge/node/internal\";\nimport { Plan",
        ] {
            assert!(!source.contains(legacy), "{legacy}");
        }
        let projection = source
            .find("const projection = installRuntimeProjection({")
            .unwrap();
        let authority = source
            .find("const authority = installGeneratedSchemaAuthority({")
            .unwrap();
        assert!(projection < authority);
    }

    #[test]
    fn native_runtime_handler_and_resources_are_schema_independent() {
        let emitter = TypeScriptEmitter::new();
        assert_eq!(
            emitter.generator_handlers(),
            [ProjectionHandler::typescript_v2()]
        );
        assert_eq!(emitter.code_resources().unwrap().len(), 3);
    }
}
