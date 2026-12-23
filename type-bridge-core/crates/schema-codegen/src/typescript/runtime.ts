import {
  type StepAttributeDomain,
  installGeneratedSchemaAuthority,
  installRuntimeProjection,
  nativeCall,
  tableError,
  type InstalledRuntimeProjection,
  type CanonicalCodecOptions,
} from "@type-bridge/node/internal";
import {
  type ProxyConnectionOptions,
  ProxyConnection,
  QueryCancellation,
  QueryExecutionResourceLimits,
  QueryLimits,
} from "@type-bridge/node";
export {
  ProxyConnection,
  QueryCancellation,
  QueryExecutionResourceLimits,
  QueryLimits,
  type ProxyConnectionOptions,
  type ProxyTlsMode,
} from "@type-bridge/node";
import type { PlanAuthority } from "@type-bridge/node";
import type { Database, Model as StepModel, WriteRecord } from "@type-bridge/node";
import { Iid } from "@type-bridge/node";
export { Iid };
import { bindStepPackage, defineModel as defineStepModel, type StepModelSpec, type StepPackage } from "@type-bridge/node/internal";

const attributeScalars = new WeakMap<object, ScalarWire>();

function isTemporal(valueType: ScalarValueType): boolean {
  return ["date", "datetime", "datetime_tz", "duration"].includes(valueType);
}

function attributeInputFromWire(wire: ScalarWire): unknown {
  return isTemporal(wire.valueType) ? wire.value : scalarFromWire(wire);
}

function installAttributeScalar(result: Record<string | symbol, unknown>, wire: ScalarWire): void {
  attributeScalars.set(result, Object.freeze({ ...wire }));
  if (isTemporal(wire.valueType)) {
    Object.defineProperties(result, {
      value: { get: () => scalarFromWire(wire, (JSON.parse(String(result["__typebridgeModel"])) as { label: string }).label) },
      canonical: { enumerable: true, value: wire.value },
      toJSON: { value: () => wire.value },
    });
  } else {
    result["value"] = scalarFromWire(wire);
  }
}

const PLAYS_TOKEN_BRAND: unique symbol = Symbol("typebridge.plays-token");
const COMPLETE_BRAND: unique symbol = Symbol("typebridge.complete");
const REFERENCE_BRAND: unique symbol = Symbol("typebridge.reference");
const STRUCT_BRAND: unique symbol = Symbol("typebridge.struct");
const TYPE_TOKEN_BRAND: unique symbol = Symbol("typebridge.type-token");
const HYDRATE_COMPLETE_BRAND: unique symbol = Symbol(
  "typebridge.hydrate-complete",
);

interface Cardinality {
  readonly kind: "cardinality";
  readonly min: string;
  // Canonical cardinality encodes an unlimited maximum as "unbounded".
  readonly max: string;
}

type ProjectedModelForm = "complete" | "reference";

interface Multiplicity {
  readonly cardinality: Cardinality;
  readonly required: boolean;
  readonly container: "scalar" | "sequence";
}

interface ModelUse {
  readonly typeKey: string;
  readonly form: ProjectedModelForm;
}

declare const QUERY_DOMAIN: unique symbol;
export interface QueryAttribute<Domain extends string> extends StepAttributeDomain<Domain> {
  readonly [QUERY_DOMAIN]: Domain;
}

export interface CompleteFacet<Id extends string> {
  readonly __typebridgeModel: Id;
  readonly __typebridgeForm: "complete";
  readonly iid: Iid | null;
  readonly deleted: boolean;
  readonly [COMPLETE_BRAND]: Id;
}

export interface ReferenceFacet<Id extends string> {
  readonly __typebridgeModel: Id;
  readonly __typebridgeForm: "reference";
  readonly iid: Iid | null;
  readonly deleted: boolean;
  readonly [REFERENCE_BRAND]: Id;
}

export interface StructValue<Id extends string> {
  readonly __typebridgeStruct: Id;
  readonly [STRUCT_BRAND]: Id;
}

export interface TypeToken<Id extends string> {
  readonly kind: "type";
  readonly typeKey: Id;
  readonly id: unknown;
  readonly [TYPE_TOKEN_BRAND]: Id;
}

interface SnapshotCodecs<Row> {
  readonly encodeSnapshot: (value: Row, options?: CanonicalCodecOptions) => Uint8Array;
  readonly decodeSnapshot: (bytes: Uint8Array, options?: CanonicalCodecOptions) => Row;
}

export type ModelToken<
  Id extends string,
  Complete,
  CreateFactory,
  ReferenceFactory,
> = TypeToken<Id> & SnapshotCodecs<Complete> & {
    readonly name: string;
    readonly valueType: Exclude<ScalarValueType, "long"> | "integer" | null;
    readonly create: CreateFactory;
    readonly reference: ReferenceFactory;
    readonly encodeAttribute: (value: Complete, options?: CanonicalCodecOptions) => Uint8Array;
    readonly decodeAttribute: (bytes: Uint8Array, options?: CanonicalCodecOptions) => Complete;
    readonly encodeCreate: (value: Complete, options?: CanonicalCodecOptions) => Uint8Array;
    readonly decodeCreate: (bytes: Uint8Array, options?: CanonicalCodecOptions) => Complete;
    readonly encodeReference: (value: FactoryResult<ReferenceFactory>, options?: CanonicalCodecOptions) => Uint8Array;
    readonly decodeReference: (bytes: Uint8Array, options?: CanonicalCodecOptions) => FactoryResult<ReferenceFactory>;
    readonly metadata: unknown;
    readonly __complete?: Complete;
    readonly [HYDRATE_COMPLETE_BRAND]: (
      iid: string | null,
      input: unknown,
    ) => Complete;
  };

export type StructFactory<Id extends string, Value, Input> = {
  (input: Input): Value;
  readonly id: Id;
  readonly encode: (value: Value, options?: CanonicalCodecOptions) => Uint8Array;
  readonly decode: (bytes: Uint8Array, options?: CanonicalCodecOptions) => Value;
  readonly metadata: unknown;
};

type FactoryResult<Factory> = Factory extends (...args: never[]) => infer Value
  ? Value
  : never;

interface FieldTokenDefinition<Owner extends string, Attribute extends string> {
  readonly owner: Owner;
  readonly attribute: Attribute;
  readonly name: string;
  readonly multiplicity: Multiplicity;
  readonly key: boolean;
  readonly unique: boolean;
  readonly metadata: unknown;
}

interface RoleTokenDefinition<Owner extends string, Role extends string> {
  readonly owner: Owner;
  readonly role: Role;
  readonly name: string;
  readonly acceptedPlayers: readonly string[];
  readonly specializes: unknown | null;
  readonly multiplicity: Multiplicity;
  readonly abstract: boolean;
  readonly metadata: unknown;
}

interface CreateMemberDefinition {
  readonly name: string;
  readonly multiplicity: Multiplicity;
  readonly accepted?: readonly ModelUse[];
}

type ScalarValueType =
  | "string"
  | "long"
  | "double"
  | "boolean"
  | "date"
  | "datetime"
  | "datetime_tz"
  | "decimal"
  | "duration"
  | `vector(${number}, "float32")`;

interface ModelDefinition<Id extends string> {
  readonly typeKey: Id;
  readonly id: unknown;
  readonly name: string;
  readonly valueType: ScalarValueType | null;
  readonly fields: Readonly<Record<string, FieldTokenDefinition<string, string>>>;
  readonly roles: Readonly<Record<string, RoleTokenDefinition<string, string>>>;
  readonly completeMembers: readonly CreateMemberDefinition[];
  readonly createEnabled: boolean;
  readonly createMembers: readonly CreateMemberDefinition[];
  readonly referenceEnabled: boolean;
  readonly referenceKeys: readonly string[];
  readonly metadata: unknown;
}

interface RuntimeModelToken {
  readonly typeKey: string;
  readonly name: string;
  readonly valueType: Exclude<ScalarValueType, "long"> | "integer" | null;
  readonly create: unknown;
  readonly reference: unknown;
  readonly [COMPLETE_BRAND]?: string;
  readonly [REFERENCE_BRAND]?: string;
  readonly [HYDRATE_COMPLETE_BRAND]: (
    iid: string | null,
    input: unknown,
  ) => unknown;
}

interface RuntimeModelDefinition {
  readonly fields: object;
  readonly roles: object;
  readonly valueType: ScalarValueType | null;
  readonly createMembers: readonly CreateMemberDefinition[];
  readonly completeMembers: readonly CreateMemberDefinition[];
  readonly referenceKeys: readonly string[];
  readonly metadata: unknown;
}

interface RuntimeModelEntry {
  readonly token: RuntimeModelToken;
  readonly definition: RuntimeModelDefinition;
}

interface ScalarWire {
  readonly valueType: ScalarValueType;
  readonly value: string | number | boolean | readonly number[];
}

/** A vector's elements: finite numbers. Its length is the plan's one check. */
function isVectorElements(value: unknown): value is readonly number[] {
  return Array.isArray(value) && value.every((element) => typeof element === "number" && Number.isFinite(element));
}

function isScalarWireValue(value: unknown): value is ScalarWire["value"] {
  return typeof value === "string" || typeof value === "number" || typeof value === "boolean" || isVectorElements(value);
}

interface ProjectedWire {
  readonly typeKey: string;
  readonly form: ProjectedModelForm;
  readonly iid: string | null;
  readonly value: ScalarWire | null;
  readonly values: Readonly<Record<string, unknown>>;
}

const runtimeModels = new Map<string, RuntimeModelEntry>();
const attributeTypeKeys = new Map<string, string>();
let installedProjection: InstalledRuntimeProjection | null = null;
let installedQueryAuthority: PlanAuthority | null = null;

interface StructFieldDefinition {
  readonly name: string;
  readonly valueType: ScalarValueType;
  readonly optional: boolean;
}

function assertRecord(
  value: unknown,
  context: string,
): asserts value is Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new TypeError(`${context} must be an object`);
  }
}

function validateMultiplicity(
  name: string,
  value: unknown,
  multiplicity: Multiplicity,
): void {
  if (
    multiplicity.container === "sequence" &&
    value !== undefined &&
    value !== null &&
    !Array.isArray(value)
  ) {
    throw new TypeError(`${name} must be a sequence`);
  }
  if (multiplicity.container === "scalar" && Array.isArray(value)) {
    throw new TypeError(`${name} must be scalar`);
  }
}

function validateAccepted(
  name: string,
  value: unknown,
  accepted: readonly ModelUse[],
): void {
  if (value === undefined || value === null) {
    return;
  }
  const values: readonly unknown[] = Array.isArray(value) ? value : [value];
  for (const candidate of values) {
    assertRecord(candidate, name);
    const matches = accepted.some(
      (model) =>
        candidate["__typebridgeModel"] === model.typeKey &&
        candidate["__typebridgeForm"] === model.form,
    );
    if (!matches) {
      throw new TypeError(`${name} has an incompatible projected model form`);
    }
  }
}

function matchesScalar(
  value: unknown,
  valueType: ScalarValueType,
): boolean {
  switch (valueType) {
    case "string":
    case "decimal":
    case "duration":
      return typeof value === "string";
    case "long":
      return (
        typeof value === "bigint" &&
        value >= -(1n << 63n) &&
        value <= (1n << 63n) - 1n
      );
    case "double":
      return typeof value === "number" && Number.isFinite(value);
    case "boolean":
      return typeof value === "boolean";
    case "date":
      return typeof value === "string" || (value instanceof Date && value.getTime() % 86_400_000 === 0);
    case "datetime":
    case "datetime_tz":
      return typeof value === "string" || (value instanceof Date && Number.isFinite(value.getTime()));
    default:
      return isVectorElements(value);
  }
}

function validateScalar(name: string, value: unknown, valueType: ScalarValueType): void {
  if (!matchesScalar(value, valueType)) {
    throw new TypeError(`${name} must be a canonical ${valueType} scalar`);
  }
}

function freezeValue(value: unknown): unknown {
  return Array.isArray(value) ? Object.freeze([...value]) : value;
}

/**
 * Check a host value of attribute `typeKey` natively, as construction does:
 * its scalar domain, then, unless `check` is `"domain"`, the attribute's
 * constraints, and, when it is `"field"`, the constraints of the ownership
 * `owns` too. A value outside the domain is `wrong_scalar_domain`; a refusal
 * names the field `owns` when given, else the attribute.
 */
function checkAttributeValue(
  typeKey: string, value: unknown, owns: string | null = null, check: "domain" | "attribute" | "field" = "attribute",
): ScalarWire {
  const valueType = runtimeModels.get(typeKey)?.definition.valueType;
  if (valueType == null) throw tableError("internal_failure", "the attribute is not registered by this package");
  // JSON turns non-finite numbers into null. Only numeric arrays reach the
  // native vector check, so it can distinguish those elements from a host
  // value of another domain (the whole value is null).
  const vector = valueType.startsWith("vector(") && Array.isArray(value) ? [...value] : undefined;
  const wire = vector !== undefined
    ? { valueType, value: vector.every((element) => typeof element === "number") ? vector : null }
    : matchesScalar(value, valueType) ? scalarToWire(valueType, value) : { valueType, value: null };
  return JSON.parse(requireProjection().validateAttributeValueJson(typeKey, JSON.stringify(wire), owns, check)) as ScalarWire;
}

/**
 * A field as its own model owns it, `{owner, attribute}`. A value given for it
 * is refused there: TypeDB names the instance's own type, not the supertype
 * that declares the ownership.
 */
function fieldIdentity(field: FieldTokenDefinition<string, string>): string {
  return JSON.stringify({ owner: JSON.parse(field.owner) as unknown, attribute: JSON.parse(field.attribute) as unknown });
}

/** Each attribute's constructor taking the field its value is given for. */
const attributeConstructors = new Map<string, (input: unknown, owns: string) => unknown>();

function snapshotCodecs<Row>(typeKey: string, exact: boolean): SnapshotCodecs<Row> {
  return {
    encodeSnapshot(value: Row, options: CanonicalCodecOptions = {}): Uint8Array {
      const wire = lowerProjectedValue(value);
      if ((exact && wire.typeKey !== typeKey) || wire.form !== "complete" || wire.iid === null) {
        throw new TypeError("encodeSnapshot requires a hydrated model of the requested type");
      }
      return requireProjection().encodeRecordJsonControlled("snapshot", typeKey, JSON.stringify(wire), options);
    },
    decodeSnapshot(bytes: Uint8Array, options: CanonicalCodecOptions = {}): Row {
      const projection = requireProjection();
      const wire = parseProjectedWire(JSON.parse(projection.decodeRecordJsonControlled("snapshot", typeKey, bytes, options)));
      if (wire.form !== "complete" || wire.iid === null || wire.value !== null) {
        throw tableError("internal_failure", "decodeSnapshot returned an invalid snapshot wire");
      }
      return hydrateProjectedValue(wire, exact ? typeKey : undefined) as Row;
    },
  };
}

function defineBaseModel<
  Id extends string,
  Complete,
  CreateFactory,
  ReferenceFactory,
>(
  definition: ModelDefinition<Id>,
): ModelToken<Id, Complete, CreateFactory, ReferenceFactory> {
  const materializeComplete = (
    input: unknown,
    iid: string | null,
    members: readonly CreateMemberDefinition[],
    context: string,
    owns: string | null = null,
  ): Complete => {
    const createInput = members === definition.createMembers;
    if (iid !== null && (typeof iid !== "string" || iid.length === 0)) {
      throw new TypeError(`${context} iid must be a non-empty string`);
    }
    const result: Record<string | symbol, unknown> = {
      __typebridgeModel: definition.typeKey,
      __typebridgeForm: "complete",
      iid: iid === null ? null : new Iid(iid),
    };
    if (definition.valueType !== null) {
      installAttributeScalar(result, checkAttributeValue(definition.typeKey, input, owns));
    } else {
      assertRecord(input, `${context} input`);
      const allowed = new Map(members.map((member) => [member.name, member]));
      for (const name of Object.keys(input)) {
        if (!allowed.has(name)) {
          throw new TypeError(`${context} received unknown member ${name}`);
        }
      }
      for (const member of members) {
        let value = input[member.name];
        const attribute =
          createInput && Object.hasOwn(definition.fields, member.name) && value != null
            ? fieldAttributeTypeKey(definition.fields, member.name)
            : undefined;
        // A vector is itself an array. Count it only after wrapping it as an attribute.
        const vector = attribute !== undefined && runtimeModels.get(attribute)?.definition.valueType?.startsWith("vector(");
        const checkMultiplicity = (): void => {
          validateMultiplicity(member.name, value, member.multiplicity);
          if (createInput) {
            validateCreateMemberCount(definition.typeKey, member.name, value);
          }
        };
        if (!vector) checkMultiplicity();
        if (attribute !== undefined) {
          const create = attributeConstructors.get(attribute);
          const field = (definition.fields as Readonly<Record<string, FieldTokenDefinition<string, string>>>)[member.name];
          if (create !== undefined && field !== undefined) {
            // A host value is constructed as its field's attribute; a model value is taken as given.
            const wrap = (item: unknown): unknown =>
              typeof item === "object" && item !== null && Object.hasOwn(item, "__typebridgeModel")
                ? item
                : create(item, fieldIdentity(field));
            value = member.multiplicity.container === "sequence" && Array.isArray(value) ? value.map(wrap) : wrap(value);
          }
        }
        if (vector) checkMultiplicity();
        if (member.accepted !== undefined) {
          validateAccepted(member.name, value, member.accepted);
        }
        if (Object.hasOwn(definition.fields, member.name)) {
          validateOwnedMember(definition.typeKey, member.name, value);
        }
        result[member.name] =
          value === undefined || value === null
            ? member.multiplicity.container === "sequence"
              ? Object.freeze([])
              : null
            : freezeValue(value);
      }
    }
    Object.defineProperty(result, COMPLETE_BRAND, {
      value: definition.typeKey,
    });
    defineDeletedState(result);
    return Object.freeze(result) as Complete;
  };
  const create = definition.createEnabled
    ? (input: unknown): Complete =>
        materializeComplete(
          input,
          null,
          definition.createMembers,
          `${definition.name}.create`,
        )
    : undefined;
  if (definition.valueType !== null && definition.createEnabled) {
    attributeConstructors.set(definition.typeKey, (input, owns) =>
      materializeComplete(input, null, definition.createMembers, `${definition.name}.create`, owns));
  }
  const reference = definition.referenceEnabled
    ? (iid: Iid | null, keys: unknown): unknown => {
        if (iid !== null && !(iid instanceof Iid)) {
          throw new TypeError(
            `${definition.name}.reference iid must be an Iid`,
          );
        }
        assertRecord(keys, `${definition.name}.reference keys`);
        const allowed = new Set(definition.referenceKeys);
        for (const name of Object.keys(keys)) {
          if (!allowed.has(name)) {
            throw new TypeError(
              `${definition.name}.reference received unknown key ${name}`,
            );
          }
        }
        for (const name of definition.referenceKeys) {
          if (!(name in keys)) {
            throw new TypeError(
              `${definition.name}.reference is missing key ${name}`,
            );
          }
        }
        const result: Record<string | symbol, unknown> = {
          __typebridgeModel: definition.typeKey,
          __typebridgeForm: "reference",
          iid,
          ...keys,
        };
        Object.defineProperty(result, REFERENCE_BRAND, {
          value: definition.typeKey,
        });
        defineDeletedState(result);
        return Object.freeze(result);
      }
    : undefined;
  const token = Object.assign(
    {
      kind: "type" as const,
      typeKey: definition.typeKey,
      id: definition.id,
      name: definition.name,
      valueType: definition.valueType === "long" ? "integer" as const : definition.valueType,
      create,
      reference,
      encodeAttribute: (
        value: Complete,
        options: CanonicalCodecOptions = {},
      ): Uint8Array => {
        if (definition.valueType === null) {
          throw new TypeError(
            `${definition.name}.encodeAttribute requires an attribute token`,
          );
        }
        const wire = lowerProjectedValue(value);
        if (
          wire.typeKey !== definition.typeKey ||
          wire.form !== "complete" ||
          wire.iid !== null ||
          wire.value === null
        ) {
          throw new TypeError(
            `${definition.name}.encodeAttribute requires its exact attribute value`,
          );
        }
        return requireProjection().encodeRecordJsonControlled(
          "attribute",
          definition.typeKey,
          JSON.stringify(wire),
          options,
        );
      },
      decodeAttribute: (
        bytes: Uint8Array,
        options: CanonicalCodecOptions = {},
      ): Complete => {
        if (definition.valueType === null) {
          throw new TypeError(
            `${definition.name}.decodeAttribute requires an attribute token`,
          );
        }
        const wire = parseProjectedWire(
          JSON.parse(
            requireProjection().decodeRecordJsonControlled(
              "attribute",
              definition.typeKey,
              bytes,
              options,
            ),
          ) as unknown,
        );
        if (
          wire.typeKey !== definition.typeKey ||
          wire.form !== "complete" ||
          wire.iid !== null ||
          wire.value === null
        ) {
          throw tableError(
            "internal_failure",
            `${definition.name}.decodeAttribute returned an invalid attribute wire`,
          );
        }
        return materializeComplete(
          attributeInputFromWire(wire.value),
          null,
          [],
          `${definition.name}.decodeAttribute`,
        );
      },
      encodeCreate: (
        value: Complete,
        options: CanonicalCodecOptions = {},
      ): Uint8Array => {
        const wire = lowerProjectedValue(value);
        if (wire.typeKey !== definition.typeKey || wire.iid !== null) {
          throw new TypeError(
            `${definition.name}.encodeCreate requires its exact create value`,
          );
        }
        return requireProjection().encodeRecordJsonControlled(
          "create",
          definition.typeKey,
          JSON.stringify(wire),
          options,
        );
      },
      decodeCreate: (
        bytes: Uint8Array,
        options: CanonicalCodecOptions = {},
      ): Complete => {
        const wire = parseProjectedWire(
          JSON.parse(
            requireProjection().decodeRecordJsonControlled(
              "create",
              definition.typeKey,
              bytes,
              options,
            ),
          ) as unknown,
        );
        if (
          wire.typeKey !== definition.typeKey ||
          wire.form !== "complete" ||
          wire.iid !== null ||
          wire.value !== null
        ) {
          throw tableError(
            "internal_failure",
            `${definition.name}.decodeCreate returned an invalid create wire`,
          );
        }
        const values: Record<string, unknown> = {};
        for (const member of definition.createMembers) {
          values[member.name] =
            member.name in wire.values
              ? hydrateMemberValue(wire.values[member.name])
              : undefined;
        }
        return materializeComplete(
          values,
          null,
          definition.createMembers,
          `${definition.name}.decodeCreate`,
        );
      },
      encodeReference: (
        value: FactoryResult<ReferenceFactory>,
        options: CanonicalCodecOptions = {},
      ): Uint8Array => {
        const wire = lowerProjectedValue(value);
        if (wire.typeKey !== definition.typeKey || wire.form !== "reference") {
          throw new TypeError(
            `${definition.name}.encodeReference requires its exact detached reference`,
          );
        }
        return requireProjection().encodeRecordJsonControlled(
          "reference",
          definition.typeKey,
          JSON.stringify(wire),
          options,
        );
      },
      decodeReference: (
        bytes: Uint8Array,
        options: CanonicalCodecOptions = {},
      ): FactoryResult<ReferenceFactory> => {
        const wire = parseProjectedWire(
          JSON.parse(
            requireProjection().decodeRecordJsonControlled(
              "reference",
              definition.typeKey,
              bytes,
              options,
            ),
          ) as unknown,
        );
        if (wire.typeKey !== definition.typeKey || wire.form !== "reference") {
          throw tableError(
            "internal_failure",
            `${definition.name}.decodeReference returned an invalid reference wire`,
          );
        }
        const keys = Object.fromEntries(
          definition.referenceKeys.map((name) => [
            name,
            hydrateMemberValue(wire.values[name]),
          ]),
        );
        if (typeof reference !== "function") {
          throw new TypeError(`${definition.name} has no reference projection`);
        }
        return reference(wire.iid === null ? null : new Iid(wire.iid), keys) as FactoryResult<ReferenceFactory>;
      },
      ...snapshotCodecs<Complete>(definition.typeKey, true),
      metadata: definition.metadata,
    },
  );
  Object.defineProperty(token, TYPE_TOKEN_BRAND, { value: definition.typeKey });
  Object.defineProperty(token, HYDRATE_COMPLETE_BRAND, {
    value: (iid: string | null, input: unknown): Complete =>
      materializeComplete(
        input,
        iid,
        definition.completeMembers,
        `${definition.name}.hydrate`,
      ),
  });
  const modelToken = token as ModelToken<
    Id,
    Complete,
    CreateFactory,
    ReferenceFactory
  >;
  if (runtimeModels.has(definition.typeKey)) {
    throw new TypeError(
      `duplicate generated model token ${definition.typeKey}`,
    );
  }
  runtimeModels.set(definition.typeKey, { token: modelToken, definition });
  if (definition.valueType !== null) {
    assertRecord(definition.id, "ordered attribute definition identity");
    const label = definition.id["label"];
    if (definition.id["kind"] !== "attribute" || typeof label !== "string") {
      throw new TypeError("ordered attribute definition has an invalid identity");
    }
    attributeTypeKeys.set(JSON.stringify(label), definition.typeKey);
  }
  return modelToken;
}

/** Run a native composition call; a core refusal surfaces as `TypeBridgeError`. */
function coreCall<Result>(operation: () => Result): Result {
  return nativeCall(operation);
}

// The core decides the cardinality rule; a refusal is its structured error.
// Hydrated complete members are not checked here: the core hydrated them.
function validateCreateMemberCount(
  typeKey: string,
  name: string,
  value: unknown,
): void {
  const count =
    value === undefined || value === null
      ? 0
      : Array.isArray(value)
        ? value.length
        : 1;
  coreCall(() =>
    requireProjection().validateMemberCardinality(typeKey, name, count),
  );
}

function validateOwnedMember(
  typeKey: string,
  name: string,
  value: unknown,
): void {
  if (value === undefined || value === null) {
    return;
  }
  const values: readonly unknown[] = Array.isArray(value) ? value : [value];
  for (const candidate of values) {
    assertRecord(candidate, name);
    const attributeTypeKey = candidate["__typebridgeModel"];
    if (typeof attributeTypeKey !== "string") {
      throw new TypeError(`${name} has no projected attribute identity`);
    }
    const attribute = runtimeModels.get(attributeTypeKey);
    if (attribute === undefined || attribute.definition.valueType === null) {
      throw new TypeError(`${name} is not an exact projected attribute value`);
    }
    requireProjection().validateFieldValueJson(
      typeKey,
      name,
      JSON.stringify(
        attributeScalars.get(candidate) ?? scalarToWire(attribute.definition.valueType, candidate["value"]),
      ),
    );
  }
}

function fieldAttributeTypeKey(fields: object, name: string): string {
  const token = (fields as Readonly<Record<string, unknown>>)[name];
  if (token === null || typeof token !== "object") {
    throw tableError("internal_failure", `native projected wire has no field definition for ${name}`);
  }
  const field = token as FieldTokenDefinition<string, string>;
  const attributeTypeKey = attributeTypeKeys.get(field.attribute);
  if (attributeTypeKey === undefined) {
    throw tableError("internal_failure", `native projected wire has no attribute model for ${name}`);
  }
  return attributeTypeKey;
}

/** A constructed or decoded model is never a deleted row: only a step's delete answers one. */
function defineDeletedState(value: Record<string | symbol, unknown>): void {
  Object.defineProperty(value, "deleted", { enumerable: true, value: false });
}

function iidText(iid: Iid): string {
  if (!(iid instanceof Iid)) throw new TypeError("IID arguments require Iid values");
  return iid.toString();
}

function lowerProjectedValue(value: unknown): ProjectedWire {
  assertRecord(value, "projected value");
  const typeKey = value["__typebridgeModel"];
  const form = value["__typebridgeForm"];
  if (
    typeof typeKey !== "string" ||
    (form !== "complete" && form !== "reference")
  ) {
    throw new TypeError("value is not a generated projected model");
  }
  const entry = runtimeModels.get(typeKey);
  if (entry === undefined) {
    throw new TypeError(
      "value belongs to a different generated runtime projection",
    );
  }
  // A step row's class carries the brand; a 2.x facade carries its own.
  if (
    form === "complete" &&
    (value as Record<symbol, unknown>)[COMPLETE_BRAND] !== typeKey
  ) {
    throw new TypeError(
      "complete value does not carry the generated nominal brand",
    );
  }
  if (
    form === "reference" &&
    (value as Record<symbol, unknown>)[REFERENCE_BRAND] !== typeKey
  ) {
    throw new TypeError(
      "reference value does not carry the generated nominal brand",
    );
  }
  const identity = value["iid"];
  const iid = identity === null ? null : iidText(identity as Iid);
  if (entry.definition.valueType !== null) {
    if (form !== "complete") {
      throw new TypeError("attribute values cannot use a reference projection");
    }
    return {
      typeKey,
      form,
      iid,
      value: attributeScalars.get(value)
        ?? (isTemporal(entry.definition.valueType) && typeof value["canonical"] === "string"
          ? { valueType: entry.definition.valueType, value: value["canonical"] }
          : scalarToWire(entry.definition.valueType, value["value"])),
      values: {},
    };
  }
  const members =
    form === "complete"
      ? iid === null
        ? entry.definition.createMembers
        : entry.definition.completeMembers
      : entry.definition.referenceKeys.map((name) => ({
          name,
          multiplicity: {
            cardinality: { kind: "cardinality", min: "1", max: "1" },
            required: true,
            container: "scalar",
          },
        }));
  const values: Record<string, unknown> = {};
  for (const member of members) {
    values[member.name] = lowerMemberValue(value[member.name]);
  }
  return { typeKey, form, iid, value: null, values };
}

function lowerMemberValue(value: unknown): unknown {
  if (value === null || value === undefined) {
    return null;
  }
  if (Array.isArray(value)) {
    return value.map(lowerProjectedValue);
  }
  return lowerProjectedValue(value);
}

function scalarToWire(valueType: ScalarValueType, value: unknown): ScalarWire {
  validateScalar("projected attribute value", value, valueType);
  if (isTemporal(valueType) && typeof value === "string") return { valueType, value };
  if (Array.isArray(value)) return { valueType, value: Object.freeze([...value]) };
  switch (valueType) {
    case "long":
      return { valueType, value: (value as bigint).toString() };
    case "double":
      return { valueType, value: Object.is(value, -0) ? "-0" : (value as number) };
    case "date": {
      const iso = canonicalOrderedTemporalIso((value as Date).toISOString());
      if (!iso.endsWith("T00:00:00.000Z")) {
        throw new TypeError("date attributes require UTC midnight");
      }
      return { valueType, value: iso.slice(0, iso.indexOf("T")) };
    }
    case "datetime":
      return {
        valueType,
        value: canonicalDateTime(canonicalOrderedTemporalIso((value as Date).toISOString()), false),
      };
    case "datetime_tz":
      return {
        valueType,
        value: canonicalDateTime(canonicalOrderedTemporalIso((value as Date).toISOString()), true),
      };
    default:
      return { valueType, value: value as string | number | boolean };
  }
}

function canonicalDateTime(iso: string, timezone: boolean): string {
  const withoutZeroFraction = iso.replace(/\.([0-9]+)Z$/, (_match, fraction: string) => {
    const digits = fraction.replace(/0+$/, "");
    return digits.length === 0 ? "Z" : `.${digits}Z`;
  });
  return timezone ? withoutZeroFraction : withoutZeroFraction.slice(0, -1);
}

function parseProjectedWire(value: unknown): ProjectedWire {
  assertRecord(value, "native projected wire");
  const typeKey = value["typeKey"];
  const form = value["form"];
  const iid = value["iid"];
  const scalar = value["value"];
  const values = value["values"];
  if (
    typeof typeKey !== "string" ||
    (form !== "complete" && form !== "reference")
  ) {
    throw new TypeError(
      "native projected wire has an invalid model identity or form",
    );
  }
  if (iid !== null && (typeof iid !== "string" || iid.length === 0)) {
    throw new TypeError("native projected wire has an invalid IID");
  }
  assertRecord(values, "native projected wire values");
  let scalarWire: ScalarWire | null = null;
  if (scalar !== null) {
    assertRecord(scalar, "native scalar wire");
    const valueType = scalar["valueType"];
    if (!isScalarValueType(valueType)) {
      throw new TypeError("native scalar wire has an invalid value type");
    }
    const scalarValue = scalar["value"];
    if (!isScalarWireValue(scalarValue)) {
      throw new TypeError("native scalar wire has an invalid value");
    }
    scalarWire = { valueType, value: scalarValue };
  }
  return { typeKey, form, iid, value: scalarWire, values };
}

function hydrateProjectedValue(
  wire: ProjectedWire,
  expectedTypeKey?: string,
): unknown {
  if (expectedTypeKey !== undefined && wire.typeKey !== expectedTypeKey) {
    throw new TypeError(
      "native projected wire returned a different concrete type",
    );
  }
  const entry = runtimeModels.get(wire.typeKey);
  if (entry === undefined) {
    throw new TypeError(
      "native projected wire references an unregistered model",
    );
  }
  if (entry.definition.valueType !== null) {
    if (
      wire.form !== "complete" ||
      wire.value === null ||
      Object.keys(wire.values).length !== 0
    ) {
      throw new TypeError("native attribute wire has an invalid shape");
    }
    return entry.token[HYDRATE_COMPLETE_BRAND](
      null,
      attributeInputFromWire(wire.value),
    );
  }
  const names =
    wire.form === "complete"
      ? entry.definition.completeMembers.map((member) => member.name)
      : entry.definition.referenceKeys;
  const values: Record<string, unknown> = {};
  for (const name of names) {
    if (!(name in wire.values)) {
      throw new TypeError(`native projected wire is missing member ${name}`);
    }
    values[name] = hydrateMemberValue(wire.values[name]);
  }
  if (wire.form === "complete") {
    return entry.token[HYDRATE_COMPLETE_BRAND](wire.iid, values);
  }
  if (typeof entry.token.reference !== "function") {
    throw new TypeError(
      "native reference wire has no IID or reference factory",
    );
  }
  return entry.token.reference(wire.iid === null ? null : new Iid(wire.iid), values);
}

function hydrateMemberValue(value: unknown): unknown {
  if (value === null) {
    return null;
  }
  if (Array.isArray(value)) {
    return Object.freeze(
      value.map((item) => hydrateProjectedValue(parseProjectedWire(item))),
    );
  }
  return hydrateProjectedValue(parseProjectedWire(value));
}

function scalarFromWire(wire: ScalarWire, column?: number | string | { readonly structField: string }): unknown {
  const context = typeof column === "number" ? `${wire.valueType} scalar column ${column}`
    : typeof column === "object" ? `struct ${column.structField} ${wire.valueType}` : column ?? wire.valueType;
  const advice = typeof column === "object" ? "; struct fields do not retain canonical text"
    : "; select the attribute/model and use .canonical";
  switch (wire.valueType) {
    case "long":
      if (typeof wire.value !== "string")
        throw tableError("internal_failure", "long wire requires a string");
      return BigInt(wire.value);
    case "date":
    case "datetime":
    case "datetime_tz": {
      if (typeof wire.value !== "string") throw tableError("internal_failure", `${wire.valueType} wire requires a string`);
      let text = wire.value.replace(/\[[^\]]+\]$/, "");
      const year = /^([+-]?\d+)-/.exec(text)?.[1];
      if (year !== undefined && (year.startsWith("-") || year.startsWith("+") || year.length > 4)) {
        text = text.replace(year, `${Number(year) < 0 ? "-" : "+"}${Math.abs(Number(year)).toString().padStart(6, "0")}`);
      }
      if (/\.\d{3}\d*[1-9]\d*(?:Z|[+-]\d{2}:\d{2}(?::\d{2})?)?$/.test(text)) {
        throw tableError("temporal_native_view_unrepresentable", `${context} native view loses sub-millisecond precision${advice}`);
      }
      if (wire.valueType === "date") text += "T00:00:00.000Z";
      if (wire.valueType === "datetime") text += "Z";
      const secondsOffset = /([+-])(\d{2}):(\d{2}):(\d{2})$/.exec(text);
      let date: Date;
      if (secondsOffset !== null) {
        const local = new Date(`${text.slice(0, -9)}Z`);
        const seconds = Number(secondsOffset[2]) * 3600 + Number(secondsOffset[3]) * 60 + Number(secondsOffset[4]);
        date = new Date(local.getTime() - (secondsOffset[1] === "-" ? -seconds : seconds) * 1000);
      } else {
        date = new Date(text);
      }
      if (!Number.isFinite(date.getTime())) throw tableError("temporal_native_view_unrepresentable", `${context} native view exceeds Date's range${advice}`);
      return date;
    }
    case "double":
      if (wire.value === "-0") return -0;
      if (typeof wire.value !== "number")
        throw tableError("internal_failure", "double wire requires a finite number or signed zero");
      return wire.value;
    default:
      return Array.isArray(wire.value) ? Object.freeze([...wire.value]) : wire.value;
  }
}

function isScalarValueType(value: unknown): value is ScalarValueType {
  return (
    typeof value === "string" &&
    ([
      "string",
      "long",
      "double",
      "boolean",
      "date",
      "datetime",
      "datetime_tz",
      "decimal",
      "duration",
    ].includes(value) || /^vector\([1-9][0-9]*, "float32"\)$/.test(value))
  );
}

function requireProjection(): InstalledRuntimeProjection {
  if (installedProjection === null) {
    throw tableError("internal_failure", "generated runtime projection is not installed");
  }
  return installedProjection;
}

function encodePlanScalar(kind: Exclude<ScalarValueType, "long"> | "integer" | "iid", value: unknown): unknown {
  if (kind === "iid") {
    iidText(value as Iid);
    return value;
  }
  const wire = scalarToWire(kind === "integer" ? "long" : kind, value);
  return kind === "integer" || kind === "double" ? value : wire.value;
}

// ---- Step values: the generated models of `steps.ts`.

type StepCell = readonly unknown[];
type StepConstructor = new (cell: StepCell) => object;

function stepScalar(valueType: ScalarValueType, raw: unknown): unknown {
  return scalarFromWire({ valueType, value: raw as ScalarWire["value"] });
}

const stepAttributeClasses = new Map<string, new (raw: unknown) => object>();

/** The attribute class of `typeKey`: as hydrated today, with temporal text kept as `canonical`. */
function stepAttributeClass(typeKey: string): new (raw: unknown) => object {
  let Attribute = stepAttributeClasses.get(typeKey);
  if (Attribute !== undefined) return Attribute;
  const domain = runtimeModels.get(typeKey)?.definition.valueType;
  if (domain === undefined || domain === null) throw tableError("internal_failure", "step attribute has no scalar domain");
  const valueType: ScalarValueType = domain;
  const label = (JSON.parse(typeKey) as { label: string }).label;
  if (isTemporal(valueType)) {
    Attribute = class {
      readonly __typebridgeModel = typeKey;
      readonly __typebridgeForm = "complete";
      readonly iid = null;
      readonly deleted = false;
      constructor(readonly canonical: unknown) {}
      get value(): unknown { return scalarFromWire({ valueType, value: this.canonical as string }, label); }
      toJSON(): unknown { return this.canonical; }
    };
  } else {
    Attribute = class {
      readonly __typebridgeModel = typeKey;
      readonly __typebridgeForm = "complete";
      readonly iid = null;
      readonly deleted = false;
      readonly value: unknown;
      constructor(raw: unknown) { this.value = stepScalar(valueType, raw); }
    };
  }
  Object.defineProperty(Attribute.prototype, COMPLETE_BRAND, { value: typeKey });
  stepAttributeClasses.set(typeKey, Attribute);
  return Attribute;
}

const stepModelClasses = new Map<string, StepConstructor>();
const stepTypeKeys = new Map<string, string>();

function stepTypeKey(label: unknown): string {
  if (stepTypeKeys.size === 0) {
    for (const typeKey of runtimeModels.keys()) {
      const id = JSON.parse(typeKey) as { kind: string; label: string };
      if (id.kind !== "attribute") stepTypeKeys.set(id.label, typeKey);
    }
  }
  const typeKey = stepTypeKeys.get(label as string);
  if (typeKey === undefined) throw tableError("hydrated_result_mismatch", "a step answered a model this package does not define");
  return typeKey;
}

/**
 * The class a positional cell of `typeKey` fills, built once from the
 * definition: `[label, iid, deleted, field.., role..]` for a root,
 * `[label, iid, field..]` for a complete player, `[label, iid, key..]` for
 * a reference. The core proved the values; nothing is validated here.
 */
function stepModelClass(typeKey: string, form: "root" | "complete" | "reference"): StepConstructor {
  const cacheKey = `${form}:${typeKey}`;
  const cached = stepModelClasses.get(cacheKey);
  if (cached !== undefined) return cached;
  const entry = runtimeModels.get(typeKey);
  if (entry === undefined) throw tableError("internal_failure", "a step answered an unregistered model");
  const { definition } = entry;
  const decoders: ((value: unknown) => unknown)[] = [];
  const lines: string[] = [];
  let column = form === "root" ? 3 : 2;
  const members = form === "reference"
    ? definition.referenceKeys.map((name) => ({ name, multiplicity: { container: "scalar" } as const, accepted: undefined }))
    : definition.completeMembers.filter((member) => form === "root" || Object.hasOwn(definition.fields, member.name));
  for (const member of members) {
    let decode: (value: unknown) => unknown;
    if (Object.hasOwn(definition.fields, member.name)) {
      const Attribute = stepAttributeClass(fieldAttributeTypeKey(definition.fields, member.name));
      decode = (raw) => new Attribute(raw);
    } else {
      const players = new Map((member.accepted ?? []).map((use) => [use.typeKey, use.form] as const));
      decode = (cell) => {
        const player = cell as StepCell;
        const playerKey = stepTypeKey(player[0]);
        const playerForm = players.get(playerKey);
        if (playerForm === undefined) throw tableError("hydrated_result_mismatch", "a step answered a player its role does not accept");
        return new (stepModelClass(playerKey, playerForm))(player);
      };
    }
    decoders.push(decode);
    const index = decoders.length - 1;
    const value = `cell[${column}]`;
    lines.push(member.multiplicity.container === "sequence"
      ? `this[${JSON.stringify(member.name)}] = Object.freeze(${value}.map(decoders[${index}]));`
      : `this[${JSON.stringify(member.name)}] = ${value} === null ? null : decoders[${index}](${value});`);
    column += 1;
  }
  const deleted = form === "root" ? "cell[2]" : "false";
  const modelForm = form === "reference" ? "reference" : "complete";
  // One constructor per model gives V8 one hidden class per model.
  const Model = new Function("decoders", "Iid", `return function StepModel(cell) {
    this.__typebridgeModel = ${JSON.stringify(typeKey)};
    this.__typebridgeForm = ${JSON.stringify(modelForm)};
    this.iid = new Iid(cell[1]);
    this.deleted = ${deleted};
    ${lines.join("\n    ")}
    Object.freeze(this);
  };`)(decoders, Iid) as StepConstructor;
  Object.defineProperty(Model.prototype, form === "reference" ? REFERENCE_BRAND : COMPLETE_BRAND, { value: typeKey });
  stepModelClasses.set(cacheKey, Model);
  return Model;
}

const stepRecords = new WeakMap<object, ProjectedWire>();
const playerLookups = new Map<string, (wire: ProjectedWire) => unknown>();

export const __stepPackage: StepPackage = {
  projection: () => requireProjection().nativeHandle(),
  literal: (kind, value, field) => {
    // A field's value is checked as construction checks it; a comparison takes any value of the domain.
    if (field !== undefined) checkAttributeValue(field.spec.attributeType, value, field.spec.field, field.check);
    try {
      return encodePlanScalar(kind as Exclude<ScalarValueType, "long"> | "integer", value);
    } catch (error) {
      // An operand or a function argument names no field: a host value outside its domain is the same refusal.
      throw error instanceof TypeError ? tableError("wrong_scalar_domain") : error;
    }
  },
  value: (kind, raw) => stepScalar(kind === "integer" ? "long" : kind as ScalarValueType, raw),
  attribute: (typeKey, raw) => new (stepAttributeClass(typeKey))(raw),
  model: (cell) => new (stepModelClass(stepTypeKey(cell[0]), "root"))(cell),
  player: (value) => {
    const wire = lowerProjectedValue(value);
    const lookup = playerLookups.get(wire.typeKey);
    if (lookup === undefined) throw tableError("incompatible_role_player", "a player needs one unambiguous key. Otherwise pass a binding");
    return lookup(wire);
  },
  fields: (value, typeKey) => {
    const wire = stepRecords.get(value) ?? lowerProjectedValue(value);
    if (wire.typeKey !== typeKey || wire.form !== "complete") {
      throw new TypeError("insert and put take a complete model of their own type");
    }
    const { fields, roles } = runtimeModels.get(typeKey)!.definition;
    const inputs: Record<string, unknown> = {};
    for (const [name, member] of Object.entries(wire.values)) {
      if (member === null) continue;
      if (Object.hasOwn(roles, name)) {
        inputs[name] = hydrateMemberValue(member);
        continue;
      }
      if (!Object.hasOwn(fields, name)) continue;
      inputs[name] = Array.isArray(member) ? member.map(stepInput) : stepInput(member);
    }
    return inputs;
  },
};

/** A field value's wire as the input a named field takes: an integer as a bigint, never a number. */
function stepInput(member: unknown): unknown {
  return attributeInputFromWire((member as ProjectedWire).value as ScalarWire);
}

/** A step model's JSON form: the object `fetch { $x.* }` prints, keyed by the schema's labels. */
export interface StepModelJson<Complete, Row> {
  /** Load a create value from JSON as `fetch { $x.* }` prints it; the core checks the schema's rules. */
  readonly fromJson: (json: string) => Complete;
  /** Print a read model as `fetch { $x.* }` prints it. */
  readonly toJson: (value: Row) => string;
}

function stepModelJson<Complete, Row>(token: object, typeKey: string): StepModelJson<Complete, Row> {
  return {
    fromJson(json: string): Complete {
      if (typeof json !== "string") throw new TypeError("fromJson takes the JSON text");
      const create = (token as { readonly create?: (input: unknown) => Complete }).create;
      if (create === undefined) throw tableError("model_not_creatable");
      const wire = parseProjectedWire(JSON.parse(requireProjection().createFromJson(typeKey, json)) as unknown);
      const { createMembers, roles } = runtimeModels.get(typeKey)!.definition;
      if (Object.keys(roles).length !== 0) {
        // A key-only player need not have the fields a read model promises.
        const record = Object.freeze({ __typebridgeModel: typeKey });
        stepRecords.set(record, wire);
        return record as Complete;
      }
      const values: Record<string, unknown> = {};
      for (const member of createMembers) {
        values[member.name] = member.name in wire.values ? hydrateMemberValue(wire.values[member.name]) : undefined;
      }
      return create(values);
    },
    toJson(value: Row): string {
      const wire = lowerProjectedValue(value);
      if (wire.form !== "complete" || wire.iid === null) {
        throw new TypeError("toJson requires a read model");
      }
      return requireProjection().snapshotToJson(typeKey, JSON.stringify(wire));
    },
  };
}

const MODEL_CODECS = ["create", "reference", "encodeCreate", "decodeCreate", "encodeReference", "decodeReference"] as const;

/** A step model keeps exact create and reference codecs, snapshots its whole subtree, and reads and prints fetch JSON. */
export type StepModelCodecs<Token, Row, HasRoles extends boolean> = Pick<Token, Extract<keyof Token, typeof MODEL_CODECS[number]>> & SnapshotCodecs<Row>
  & StepModelJson<Token extends { readonly decodeCreate: (...args: never[]) => infer Complete }
      ? HasRoles extends true ? WriteRecord<Complete> : Complete
      : never, Row>;
/** The canonical codec and factory of an attribute model. */
export type StepAttributeCodecs<Token> = Pick<Token, Extract<keyof Token, "create" | "encodeAttribute" | "decodeAttribute">>;

function tokenMembers(token: object, names: readonly string[]): Record<string, unknown> {
  return Object.fromEntries(names.map((name) => [name, (token as Record<string, unknown>)[name]]));
}

/** @internal The codecs and factory of a generated attribute token (see `steps.ts`). */
export function __stepAttribute<Token extends object>(token: Token): StepAttributeCodecs<Token> {
  return Object.freeze(tokenMembers(token, ["create", "encodeAttribute", "decodeAttribute"])) as StepAttributeCodecs<Token>;
}

/**
 * @internal The step model of a generated model: its spec as the generator
 * emitted it, with the token's create and reference codecs.
 */
export function __stepModel<Model, Fields, Token extends object, K extends (keyof Fields & string) | null, Self, Concrete extends boolean, Roles extends StepModelSpec["roles"]>(
  token: Token, spec: StepModelSpec & { readonly key: K; readonly concrete: Concrete; readonly roles: Roles },
): StepModel<Model, Fields, K, Self, Concrete> & StepModelCodecs<Token, Model, keyof Roles extends never ? false : true> {
  const members = {
    ...tokenMembers(token, MODEL_CODECS),
    ...snapshotCodecs<Model>(spec.type, false),
    ...stepModelJson(token, spec.type),
  };
  const model = defineStepModel<Model, Fields, K, Self, Concrete>(__stepPackage, spec, members) as
    StepModel<Model, Fields, K, Self, Concrete> & StepModelCodecs<Token, Model, keyof Roles extends never ? false : true>;
  const key = spec.key;
  if (key !== null) {
    const { get } = model as unknown as { get(key: unknown): unknown };
    playerLookups.set(spec.type, (wire) => {
      const member = wire.values[key];
      if (member == null) throw tableError("missing_reference_identity", "supply the player key or pass a binding");
      return get(stepInput(member));
    });
  }
  return model;
}

/** Compose exact-package canonical records into one deterministic archive. */
export function encodeArchive(records: readonly Uint8Array[]): Uint8Array {
  return requireProjection().encodeArchive(records);
}

/** Verify and split one canonical archive into byte-identical records. */
export function decodeArchive(bytes: Uint8Array): readonly Uint8Array[] {
  return requireProjection().decodeArchive(bytes);
}

/** Compose records with cancellation, deadline, and tighten-only limits. */
export function encodeArchiveControlled(
  records: readonly Uint8Array[],
  options: CanonicalCodecOptions = {},
): Uint8Array {
  return requireProjection().encodeArchiveControlled(records, options);
}

/** Verify and split an archive with cancellation, deadline, and limits. */
export function decodeArchiveControlled(
  bytes: Uint8Array,
  options: CanonicalCodecOptions = {},
): readonly Uint8Array[] {
  return requireProjection().decodeArchiveControlled(bytes, options);
}

export type { CanonicalCodecOptions };

export type DirectTlsMode = "disabled" | "native_roots" | "custom_root";

export interface DirectConnectionPolicyOptions {
  readonly username?: string;
  readonly password?: string;
  readonly httpPort?: number;
  readonly tls?: DirectTlsMode;
  readonly tlsRootCa?: string;
  readonly connectionLimits?: QueryExecutionResourceLimits;
  readonly answerLimits?: QueryExecutionResourceLimits;
  readonly queryLimits?: QueryLimits;
}

/** Immutable package-owned direct connection policy with redacted credentials. */
export class DirectConnectionPolicy {
  readonly endpoint: string;
  readonly database: string;
  readonly #username: string;
  readonly #password: string;
  readonly #httpPort: number;
  readonly #tls: DirectTlsMode;
  readonly #tlsRootCa: string | undefined;
  readonly #connectionLimits: QueryExecutionResourceLimits | undefined;
  readonly #answerLimits: QueryExecutionResourceLimits | undefined;
  readonly #queryLimits: QueryLimits | undefined;

  constructor(
    endpoint: string,
    database: string,
    options: DirectConnectionPolicyOptions = {},
  ) {
    this.endpoint = endpoint;
    this.database = database;
    if ((options.username === undefined) !== (options.password === undefined) ||
        (options.username !== undefined &&
          (typeof options.username !== "string" || options.username.length === 0 ||
            typeof options.password !== "string" || options.password.length === 0))) {
      throw tableError("connection_credentials_invalid", "username and password must both be nonempty when supplied");
    }
    this.#username = options.username ?? "admin";
    this.#password = options.password ?? "password";
    this.#httpPort = options.httpPort ?? 8000;
    this.#tls = options.tls ?? "disabled";
    this.#tlsRootCa = options.tlsRootCa;
    this.#connectionLimits = options.connectionLimits;
    this.#answerLimits = options.answerLimits;
    this.#queryLimits = options.queryLimits;
    Object.freeze(this);
  }

  /** @internal Connect without exposing the credential-bearing native input. */
  __connect(
    projection: InstalledRuntimeProjection,
    cancellation?: QueryCancellation,
  ): Database {
    return projection.connectDirect({
      endpoint: this.endpoint,
      database: this.database,
      username: this.#username,
      password: this.#password,
      httpPort: this.#httpPort,
      tlsMode: this.#tls,
      ...(this.#tlsRootCa === undefined ? {} : { tlsRootCa: this.#tlsRootCa }),
      ...(this.#connectionLimits === undefined
        ? {}
        : { connectionLimits: this.#connectionLimits }),
      ...(this.#answerLimits === undefined
        ? {}
        : { answerLimits: this.#answerLimits }),
      ...(this.#queryLimits === undefined ? {} : { queryLimits: this.#queryLimits }),
      ...(cancellation === undefined ? {} : { cancellation }),
    });
  }

  toString(): string {
    return "DirectConnectionPolicy([REDACTED])";
  }
}

/** Open a database owned and verified by this generated package. */
export function connect(
  policy: DirectConnectionPolicy,
  cancellation?: QueryCancellation,
): Database {
  if (!(policy instanceof DirectConnectionPolicy)) {
    throw new TypeError("connect requires this generated package's DirectConnectionPolicy");
  }
  return bindStepPackage(policy.__connect(requireProjection(), cancellation), __stepPackage);
}

function requireQueryAuthority(): PlanAuthority {
  if (installedQueryAuthority === null) {
    throw tableError("internal_failure", "generated schema authority is not installed");
  }
  return installedQueryAuthority;
}

/**
 * Open a connection to a TypeBridge server's HTTP routes for this package.
 *
 * The server's advertisement is fetched from `endpoint`, or
 * `options.advertisement` is used as given. `connectionLimits` bounds that
 * fetch; `answerLimits` is the ceiling every session on the connection runs
 * under. Either left out takes the proxy (wire) defaults.
 */
export function connectProxy(
  endpoint: string,
  options: ProxyConnectionOptions = {},
): Promise<ProxyConnection> {
  return ProxyConnection.connect(requireQueryAuthority(), endpoint, options).then(connection => bindStepPackage(connection, __stepPackage));
}


/** One schema playing fact: a player type and the role it plays. */
export interface PlaysToken<Player extends string, Role extends string> {
  readonly kind: "plays";
  readonly player: Player;
  readonly role: Role;
  readonly name: string;
  readonly multiplicity: Multiplicity;
  readonly metadata: unknown;
  readonly [PLAYS_TOKEN_BRAND]: readonly [Player, Role];
}

export function definePlaysToken<
  Player extends string,
  Role extends string,
>(definition: {
  readonly player: Player;
  readonly role: Role;
  readonly name: string;
  readonly multiplicity: Multiplicity;
  readonly metadata: unknown;
}): PlaysToken<Player, Role> {
  return Object.freeze({ kind: "plays", ...definition }) as PlaysToken<
    Player,
    Role
  >;
}

export function defineStruct<Id extends string, Value, Input>(definition: {
  readonly id: Id;
  readonly fields: readonly StructFieldDefinition[];
  readonly metadata: unknown;
}): StructFactory<Id, Value, Input> {
  const factory = (input: unknown): Value => {
    assertRecord(input, "struct input");
    const fields = new Map(
      definition.fields.map((field) => [field.name, field]),
    );
    for (const name of Object.keys(input)) {
      if (!fields.has(name)) {
        throw new TypeError(`struct received unknown field ${name}`);
      }
    }
    const result: Record<string | symbol, unknown> = {
      __typebridgeStruct: definition.id,
    };
    for (const field of definition.fields) {
      if (!(field.name in input) && !field.optional) {
        throw new TypeError(`struct is missing field ${field.name}`);
      }
      result[field.name] = field.name in input ? input[field.name] : null;
    }
    Object.defineProperty(result, STRUCT_BRAND, { value: definition.id });
    return Object.freeze(result) as Value;
  };
  Object.defineProperties(factory, {
    id: { value: definition.id, enumerable: true },
    encode: {
      value: (
        value: Value,
        options: CanonicalCodecOptions = {},
      ): Uint8Array => {
        assertRecord(value, "struct value");
        if (
          value["__typebridgeStruct"] !== definition.id ||
          Object.getOwnPropertyDescriptor(value, STRUCT_BRAND)?.value !==
            definition.id
        ) {
          throw new TypeError("struct value has the wrong generated identity");
        }
        const values = Object.fromEntries(
          definition.fields.map((field) => [
            field.name,
            value[field.name] === null || value[field.name] === undefined
              ? null
              : scalarToWire(field.valueType, value[field.name]),
          ]),
        );
        return requireProjection().encodeRecordJsonControlled(
          "struct",
          definition.id,
          JSON.stringify({ typeKey: definition.id, values }),
          options,
        );
      },
      enumerable: true,
    },
    decode: {
      value: (
        bytes: Uint8Array,
        options: CanonicalCodecOptions = {},
      ): Value => {
        const wire = JSON.parse(
          requireProjection().decodeRecordJsonControlled(
            "struct",
            definition.id,
            bytes,
            options,
          ),
        ) as unknown;
        assertRecord(wire, "native struct wire");
        if (wire["typeKey"] !== definition.id) {
          throw tableError("internal_failure", "native struct wire has the wrong identity");
        }
        const values = wire["values"];
        assertRecord(values, "native struct wire values");
        return factory(
          Object.fromEntries(
            definition.fields.map((field) => {
              const member = values[field.name];
              if (member === null) return [field.name, null];
              assertRecord(member, `native struct member ${field.name}`);
              return [
                field.name,
                scalarFromWire(member as unknown as ScalarWire, {
                  structField: `${(JSON.parse(definition.id) as { label: string }).label}.${field.name}`,
                }),
              ];
            }),
          ),
        );
      },
      enumerable: true,
    },
    metadata: { value: definition.metadata, enumerable: true },
  });
  return Object.freeze(factory) as StructFactory<Id, Value, Input>;
}


/** Canonical collection semantics shared by every generated package. */
interface Multiplicity {
  readonly collection_mode?: "ordered_list";
}
const orderedModelDefinitions = new Map<
  string,
  ModelDefinition<string>
>();

type OrderedPackagePathSegment =
  | { readonly kind: "type"; readonly typeKey: string }
  | { readonly kind: "field"; readonly name: string }
  | { readonly kind: "role"; readonly name: string }
  | { readonly kind: "index"; readonly value: number };

function orderedMemberKind(
  member: CreateMemberDefinition,
): "field" | "role" {
  return member.accepted === undefined ? "field" : "role";
}

function rejectForeignOrderedValue(
  value: unknown,
  path: readonly OrderedPackagePathSegment[],
  completeRead = false,
): void {
  assertRecord(value, "ordered generated member");
  const typeKey = value["__typebridgeModel"];
  const form = value["__typebridgeForm"];
  const entry = typeof typeKey === "string" ? runtimeModels.get(typeKey) : undefined;
  const localBrand =
    form === "complete"
      ? Object.getOwnPropertyDescriptor(value, COMPLETE_BRAND)?.value
      : form === "reference"
        ? Object.getOwnPropertyDescriptor(value, REFERENCE_BRAND)?.value
        : undefined;
  if (
    typeof typeKey !== "string" ||
    entry === undefined ||
    localBrand !== typeKey
  ) {
    requireProjection().rejectGeneratedTokenPackageMismatch(
      JSON.stringify(path),
    );
    return;
  }
  if (entry.definition.valueType !== null) {
    return;
  }
  const members =
    form === "complete"
      ? completeRead
        ? entry.definition.completeMembers
        : entry.definition.createMembers
      : entry.definition.referenceKeys.map((name) => ({
          name,
          multiplicity: {
            cardinality: { kind: "cardinality" as const, min: "1", max: "1" },
            required: true,
            container: "scalar" as const,
          },
        }));
  for (const member of members) {
    const nested = value[member.name];
    if (nested === undefined || nested === null) {
      continue;
    }
    const values: readonly unknown[] = Array.isArray(nested) ? nested : [nested];
    values.forEach((candidate, index) =>
      rejectForeignOrderedValue(
        candidate,
        [
          ...path,
          { kind: "type", typeKey },
          { kind: orderedMemberKind(member), name: member.name },
          { kind: "index", value: index },
        ],
        completeRead,
      ),
    );
  }
}

function validateOrderedMemberPackages(
  definition: ModelDefinition<string>,
  input: unknown,
  completeRead = false,
): void {
  if (definition.valueType !== null) {
    return;
  }
  assertRecord(input, `${definition.name}.create result`);
  for (const member of definition.createMembers) {
    const value = input[member.name];
    if (value === undefined || value === null) {
      continue;
    }
    const values: readonly unknown[] = Array.isArray(value) ? value : [value];
    values.forEach((candidate, index) =>
      rejectForeignOrderedValue(
        candidate,
        [
          { kind: "type", typeKey: definition.typeKey },
          { kind: orderedMemberKind(member), name: member.name },
          { kind: "index", value: index },
        ],
        completeRead,
      ),
    );
  }
}

function canonicalOrderedTemporalIso(iso: string): string {
  if (
    (iso.startsWith("+") || iso.startsWith("-")) &&
    iso.length > 7 &&
    iso[7] === "-"
  ) {
    const sign = iso.slice(0, 1);
    const magnitude = iso.slice(1, 7).replace(/^0+(?=\d)/, "");
    const year = sign === "-" ? magnitude.padStart(4, "0") : magnitude;
    return `${sign}${year}${iso.slice(7)}`;
  }
  return iso;
}

function lowerOrderedHydratedValue(value: unknown): ProjectedWire {
  assertRecord(value, "ordered hydrated value");
  const typeKey = value["__typebridgeModel"];
  const form = value["__typebridgeForm"];
  if (typeof typeKey !== "string" || (form !== "complete" && form !== "reference")) {
    throw new TypeError("ordered hydrated value is not a generated projected model");
  }
  const entry = runtimeModels.get(typeKey);
  if (entry === undefined) {
    throw new TypeError("ordered hydrated value belongs to a different runtime projection");
  }
  if (form === "reference" || entry.definition.valueType !== null) {
    return lowerProjectedValue(value);
  }
  if (Object.getOwnPropertyDescriptor(value, COMPLETE_BRAND)?.value !== typeKey) {
    throw new TypeError("ordered hydrated value has no complete nominal brand");
  }
  const identity = value["iid"];
  const iid = identity === null ? null : iidText(identity as Iid);
  const values: Record<string, unknown> = {};
  for (const member of entry.definition.completeMembers) {
    const nested = value[member.name];
    values[member.name] = Array.isArray(nested)
      ? nested.map(lowerOrderedHydratedValue)
      : nested === null || nested === undefined
        ? null
        : lowerOrderedHydratedValue(nested);
  }
  return { typeKey, form, iid, value: null, values };
}

/** @internal Define a generated model: its factories and codecs, with the common native admission. */
export function defineModel<
  Id extends string,
  Complete,
  CreateFactory,
  ReferenceFactory,
>(
  definition: ModelDefinition<Id>,
): ModelToken<Id, Complete, CreateFactory, ReferenceFactory> {
  const original = defineBaseModel<Id, Complete, CreateFactory, ReferenceFactory>(definition);
  const descriptors = Object.getOwnPropertyDescriptors(original) as Record<
    PropertyKey,
    PropertyDescriptor
  >;
  if (typeof original.create === "function") {
    const create = original.create as (input: unknown) => Complete;
    descriptors["create"] = {
      ...descriptors["create"],
      value: (input: unknown): Complete => {
        const result = create(input);
        validateOrderedMemberPackages(definition, result);
        if (definition.valueType === null) {
          requireProjection().validateCreateJson(
            definition.typeKey,
            JSON.stringify(lowerProjectedValue(result)),
          );
        }
        return result;
      },
    };
  }
  const hydrate = original[HYDRATE_COMPLETE_BRAND] as (
    iid: string | null,
    input: unknown,
  ) => Complete;
  descriptors[HYDRATE_COMPLETE_BRAND] = {
    ...descriptors[HYDRATE_COMPLETE_BRAND],
    value: (iid: string | null, input: unknown): Complete => {
      if (definition.valueType !== null) {
        requireProjection().validateHydratedAttributeValueJson(
          definition.typeKey,
          JSON.stringify(scalarToWire(definition.valueType, input)),
        );
      }
      const result = hydrate(iid, input);
      validateOrderedMemberPackages(
        { ...definition, createMembers: definition.completeMembers },
        result,
        true,
      );
      if (definition.valueType === null) {
        requireProjection().validateThingJson(
          definition.typeKey,
          JSON.stringify(lowerOrderedHydratedValue(result)),
        );
      }
      return result;
    },
  };
  const token = Object.create(
    Object.getPrototypeOf(original),
    descriptors,
  ) as ModelToken<Id, Complete, CreateFactory, ReferenceFactory>;
  const entry = runtimeModels.get(definition.typeKey);
  if (entry === undefined || entry.token !== original) {
    throw new TypeError("ordered model token registration is inconsistent");
  }
  runtimeModels.set(definition.typeKey, { ...entry, token });
  orderedModelDefinitions.set(definition.typeKey, definition);

  Object.freeze(token);
  return token;
}



/** @internal Install authority-backed evidence for an ordered generated package. */
export function __installOrderedRuntimeProjectionPackage(
  projectionJson: string,
  semanticFingerprintJson: string,
  projectionFingerprintJson: string,
  schemaAuthorityJson: string,
): void {
  if (installedProjection !== null) {
    throw tableError("internal_failure", "generated runtime projection is already installed");
  }
  // Every generated model registered itself; the native install refuses
  // incomplete or foreign coverage.
  const projection = installRuntimeProjection({
    schemaAuthorityJson,
    projectionJson,
    semanticFingerprintJson,
    projectionFingerprintJson,
    bindings: [...runtimeModels.values()].map(({ token }) => ({
      typeKey: token.typeKey,
      targetName: token.name,
      create: typeof token.create === "function",
      reference: typeof token.reference === "function",
    })),
  });
  const authority = installGeneratedSchemaAuthority({
    schemaAuthorityJson,
    semanticFingerprintJson,
  });
  installedProjection = projection;
  installedQueryAuthority = authority;
}

