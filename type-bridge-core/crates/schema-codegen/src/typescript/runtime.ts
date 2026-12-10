import {
  type BatchWriteResult,
  type StepAttributeDomain,
  type WriteResult,
  installGeneratedSchemaAuthority,
  installRuntimeProjection,
  projectedManagerNativeCall,
  tableError,
  type InstalledRuntimeProjection,
  type CanonicalCodecOptions,
  type NativeProjectedManager,
  type NativeProjectedValueEnvelope,
  type RuntimeProjectionConnection,
  type RuntimeProjectionMatchBinding,
  type RuntimeProjectionMatchField,
  type RuntimeProjectionMatchFunctionArgument,
  type RuntimeProjectionMatchFunctionCall,
  type RuntimeProjectionMatchFunctionValue,
  type RuntimeProjectionMatchOrder,
  type RuntimeProjectionMatchPredicate,
  type RuntimeProjectionMatchQuery,
  type RuntimeProjectionMatchResult,
  type RuntimeProjectionQueryResult,
  type RuntimeProjectionReduction,
  type RuntimeProjectionMatchSelection,
  type RuntimeProjectionMatchSession,
  type RuntimeProjectionMatchThing,
  type RuntimeProjectionExplainer,
  type RuntimeProjectionRemote,
  type RuntimeProjectionRemoteExchange,
  type ProxyConnectionOptions,
  ProxyConnection,
  QueryCancellation,
  QueryExecutionResourceLimits,
  QueryLimits,
  projectedBatchDeleted,
} from "@type-bridge/node/internal";
export type { BatchWriteResult, WriteResult } from "@type-bridge/node/internal";
export {
  ProxyConnection,
  QueryCancellation,
  QueryExecutionResourceLimits,
  QueryLimits,
  type ProxyConnectionOptions,
  type ProxyTlsMode,
} from "@type-bridge/node";
import type { ExecutionProgramExplanation, PlanAuthority } from "@type-bridge/node";
import type { Database, Model as StepModel } from "@type-bridge/node";
import { Iid } from "@type-bridge/node";
import { bindStepPackage, defineModel as defineStepModel, type StepFieldSpec, type StepPackage, type StepRoleSpec } from "@type-bridge/node/internal";
import { Pending, StagedTransaction } from "@type-bridge/node/internal";
import { Plan, Handle as PlanHandle, Value as PlanValue, Expr as PlanExpr, PlanInput, planFieldToken, planMatch, planInsert, planInsertMany, type FieldToken as AuthoringFieldToken, type PlanModelAuthoring } from "@type-bridge/node/internal";
export { Iid, Plan, PlanHandle, PlanValue, PlanExpr, PlanInput, planMatch, planInsertMany };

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

const COMPLETE_BRAND: unique symbol = Symbol("typebridge.complete");
const REFERENCE_BRAND: unique symbol = Symbol("typebridge.reference");
const STRUCT_BRAND: unique symbol = Symbol("typebridge.struct");
const TYPE_TOKEN_BRAND: unique symbol = Symbol("typebridge.type-token");
const FIELD_TOKEN_BRAND: unique symbol = Symbol("typebridge.field-token");
const ROLE_TOKEN_BRAND: unique symbol = Symbol("typebridge.role-token");
const PLAYS_TOKEN_BRAND: unique symbol = Symbol("typebridge.plays-token");
const FUNCTION_TOKEN_BRAND: unique symbol = Symbol("typebridge.function-token");
const HYDRATE_COMPLETE_BRAND: unique symbol = Symbol(
  "typebridge.hydrate-complete",
);
const FUNCTION_INPUT_BRAND: unique symbol = Symbol("typebridge.function-input");
const FUNCTION_CALL_BRAND: unique symbol = Symbol("typebridge.function-call");

export interface Cardinality {
  readonly kind: "cardinality";
  readonly min: string;
  // Canonical cardinality encodes an unlimited maximum as "unbounded".
  readonly max: string;
}

export type ProjectedModelForm = "complete" | "reference";

export interface Multiplicity {
  readonly cardinality: Cardinality;
  readonly required: boolean;
  readonly container: "scalar" | "sequence";
}

export interface ModelUse {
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

/** JSON-safe values accepted by generated manager lookup filters. */
export type ProjectedManagerFilterValue =
  | string
  | number
  | boolean
  | null
  | Iid
  | CompleteFacet<string>
  | ReferenceFacet<string>
  | readonly ProjectedManagerFilterValue[];

export type ProjectedManagerKeywords = Readonly<Record<string, ProjectedManagerFilterValue>> & {
  readonly iid?: Iid;
  readonly _iid?: Iid;
  readonly iid__eq?: Iid;
  readonly _iid__eq?: Iid;
  readonly iid__in?: readonly Iid[];
  readonly _iid__in?: readonly Iid[];
};

export interface ProjectedModelManager<Complete> {
  insert(instance: Complete): WriteResult<Complete>;
  insertMany(instances: readonly Complete[]): BatchWriteResult<Complete>;
  put(instance: Complete): WriteResult<Complete>;
  putMany(instances: readonly Complete[]): BatchWriteResult<Complete>;
  /** Replace every match of an explicit keyword filter. */
  update(replacement: Complete): WriteResult<Complete>;
  /** Permanent redirect to `filter({ iid }).update(replacement)`. */
  update(iid: Iid, replacement: Complete): WriteResult<Complete>;
  /** Delete every match of an explicit keyword filter. */
  delete(): void;
  /** Permanent IID redirect to `filter({ iid }).delete()`. */
  delete(instanceOrIid: Complete | Iid): void;
  deleteReturning(iid: Iid): WriteResult<Complete>;
  deleteManyReturning(iids: readonly Iid[]): BatchWriteResult<Complete>;
  filter(
    filters: ProjectedManagerKeywords,
  ): ProjectedModelManager<Complete>;
  /** Permanent redirect to `filter({ iid }).first()`. */
  getByIid(iid: Iid): Complete | null;
  all(): readonly Complete[];
  first(): Complete | null;
  count(): bigint;
  exists(): boolean;
  /** The terminals of this manager, explained instead of executed. */
  readonly explain: ProjectedModelManagerExplain<Complete>;
}

/**
 * The terminals of a {@link ProjectedModelManager}, each returning the
 * program it would send instead of executing it. Synchronous, without
 * provider I/O, and no lifecycle hook runs.
 */
export interface ProjectedModelManagerExplain<Complete> {
  insert(instance: Complete): ExecutionProgramExplanation;
  insertMany(instances: readonly Complete[]): ExecutionProgramExplanation;
  put(instance: Complete): ExecutionProgramExplanation;
  putMany(instances: readonly Complete[]): ExecutionProgramExplanation;
  update(replacement: Complete): ExecutionProgramExplanation;
  update(iid: Iid, replacement: Complete): ExecutionProgramExplanation;
  delete(): ExecutionProgramExplanation;
  delete(instanceOrIid: Complete | Iid): ExecutionProgramExplanation;
  deleteReturning(iid: Iid): ExecutionProgramExplanation;
  deleteManyReturning(iids: readonly Iid[]): ExecutionProgramExplanation;
  getByIid(iid: Iid): ExecutionProgramExplanation;
  all(): ExecutionProgramExplanation;
  first(): ExecutionProgramExplanation;
  count(): ExecutionProgramExplanation;
  exists(): ExecutionProgramExplanation;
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

export interface FieldToken<
  Owner extends string,
  Attribute extends string,
  Value,
  Scalar = unknown,
> extends AuthoringFieldToken<Scalar, QueryDomain<Value>> {
  readonly kind: "field";
  readonly owner: Owner;
  readonly attribute: Attribute;
  readonly name: string;
  readonly multiplicity: Multiplicity;
  readonly key: boolean;
  readonly unique: boolean;
  readonly metadata: unknown;
  readonly [FIELD_TOKEN_BRAND]: (value: Value) => readonly [Owner, Attribute];
}

export interface RoleToken<
  Owner extends string,
  Role extends string,
  Player,
  SubtypeRoot = Player,
> {
  readonly kind: "role";
  readonly owner: Owner;
  readonly role: Role;
  readonly name: string;
  readonly acceptedPlayers: readonly string[];
  readonly specializes: unknown | null;
  readonly multiplicity: Multiplicity;
  readonly abstract: boolean;
  readonly metadata: unknown;
  readonly [ROLE_TOKEN_BRAND]: (
    player: Player,
    subtypeRoot: SubtypeRoot,
  ) => readonly [Owner, Role];
}

export interface PlaysToken<Player extends string, Role extends string> {
  readonly kind: "plays";
  readonly player: Player;
  readonly role: Role;
  readonly name: string;
  readonly multiplicity: Multiplicity;
  readonly metadata: unknown;
  readonly [PLAYS_TOKEN_BRAND]: readonly [Player, Role];
}

export interface FunctionToken<
  Id extends string,
  Arguments extends readonly unknown[],
  Result,
> {
  readonly kind: "function";
  readonly name: string;
  readonly metadata: unknown;
  readonly [FUNCTION_TOKEN_BRAND]: (arguments_: Arguments) => Result;
}
interface FunctionTokenState {
  readonly id: string;
}
const functionTokenStates = new WeakMap<object, FunctionTokenState>();

/** One exact session/projection-branded scalar schema-function input. */
export interface FunctionInput<out Domain> {
  readonly [FUNCTION_INPUT_BRAND]: () => Domain;
}

interface FunctionInputState {
  readonly handle: RuntimeProjectionMatchFunctionValue;
  readonly projection: InstalledRuntimeProjection;
}
const functionInputStates = new WeakMap<object, FunctionInputState>();

/** One immutable scalar schema-function call with same-domain comparisons. */
export class FunctionCall<out Domain> {
  declare readonly [FUNCTION_CALL_BRAND]: () => Domain;

  /** @internal */
  constructor(
    handle: RuntimeProjectionMatchFunctionCall,
    projection: InstalledRuntimeProjection,
  ) {
    functionCallStates.set(this, { handle, projection });
    Object.freeze(this);
  }

  eqField<Value extends { readonly value: Domain }>(
    field: BoundField<Value>,
  ): Predicate {
    return this.#compareField("equal", field);
  }
  neField<Value extends { readonly value: Domain }>(
    field: BoundField<Value>,
  ): Predicate {
    return this.#compareField("not_equal", field);
  }
  ltField<Value extends { readonly value: Domain }>(
    field: BoundField<Value>,
  ): Predicate {
    return this.#compareField("less_than", field);
  }
  leField<Value extends { readonly value: Domain }>(
    field: BoundField<Value>,
  ): Predicate {
    return this.#compareField("less_than_or_equal", field);
  }
  gtField<Value extends { readonly value: Domain }>(
    field: BoundField<Value>,
  ): Predicate {
    return this.#compareField("greater_than", field);
  }
  geField<Value extends { readonly value: Domain }>(
    field: BoundField<Value>,
  ): Predicate {
    return this.#compareField("greater_than_or_equal", field);
  }

  eqValue(value: FunctionInput<Domain>): Predicate {
    return this.#compareValue("equal", value);
  }
  neValue(value: FunctionInput<Domain>): Predicate {
    return this.#compareValue("not_equal", value);
  }
  ltValue(value: FunctionInput<Domain>): Predicate {
    return this.#compareValue("less_than", value);
  }
  leValue(value: FunctionInput<Domain>): Predicate {
    return this.#compareValue("less_than_or_equal", value);
  }
  gtValue(value: FunctionInput<Domain>): Predicate {
    return this.#compareValue("greater_than", value);
  }
  geValue(value: FunctionInput<Domain>): Predicate {
    return this.#compareValue("greater_than_or_equal", value);
  }

  eqCall(other: FunctionCall<Domain>): Predicate {
    return this.#compareCall("equal", other);
  }
  neCall(other: FunctionCall<Domain>): Predicate {
    return this.#compareCall("not_equal", other);
  }
  ltCall(other: FunctionCall<Domain>): Predicate {
    return this.#compareCall("less_than", other);
  }
  leCall(other: FunctionCall<Domain>): Predicate {
    return this.#compareCall("less_than_or_equal", other);
  }
  gtCall(other: FunctionCall<Domain>): Predicate {
    return this.#compareCall("greater_than", other);
  }
  geCall(other: FunctionCall<Domain>): Predicate {
    return this.#compareCall("greater_than_or_equal", other);
  }

  #compareField<Value extends { readonly value: Domain }>(
    operator: NativeFunctionComparison,
    field: BoundField<Value>,
  ): Predicate {
    const own = functionCallState(this);
    const other = boundFieldState(field);
    requireSameProjection(
      own.projection,
      other.projection,
      "schema function field",
    );
    return new PredicateValue(
      coreCall(() => own.handle.compareField(operator, other.handle)),
      own.projection,
    );
  }

  #compareValue(
    operator: NativeFunctionComparison,
    value: FunctionInput<Domain>,
  ): Predicate {
    const own = functionCallState(this);
    const other = functionInputState(value);
    requireSameProjection(
      own.projection,
      other.projection,
      "schema function value",
    );
    return new PredicateValue(
      coreCall(() => own.handle.compareValue(operator, other.handle)),
      own.projection,
    );
  }

  #compareCall(
    operator: NativeFunctionComparison,
    other: FunctionCall<Domain>,
  ): Predicate {
    const own = functionCallState(this);
    const right = functionCallState(other);
    requireSameProjection(
      own.projection,
      right.projection,
      "schema function call",
    );
    return new PredicateValue(
      coreCall(() => own.handle.compareCall(operator, right.handle)),
      own.projection,
    );
  }
}

type NativeFunctionComparison =
  | "equal"
  | "not_equal"
  | "less_than"
  | "less_than_or_equal"
  | "greater_than"
  | "greater_than_or_equal";

interface FunctionCallState {
  readonly handle: RuntimeProjectionMatchFunctionCall;
  readonly projection: InstalledRuntimeProjection;
}
const functionCallStates = new WeakMap<object, FunctionCallState>();

function functionInputState(value: object): FunctionInputState {
  const state = functionInputStates.get(value);
  if (state === undefined)
    throw new TypeError("invalid generated schema-function input");
  return state;
}

function functionCallState(value: object): FunctionCallState {
  const state = functionCallStates.get(value);
  if (state === undefined)
    throw new TypeError("invalid generated schema-function call");
  return state;
}

function createFunctionInput<Domain>(
  state: FunctionInputState,
): FunctionInput<Domain> {
  const value = Object.create(null) as object;
  functionInputStates.set(value, state);
  return Object.freeze(value) as FunctionInput<Domain>;
}

function createFunctionCall<Domain>(
  handle: RuntimeProjectionMatchFunctionCall,
  projection: InstalledRuntimeProjection,
): FunctionCall<Domain> {
  return new FunctionCall(handle, projection);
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
  Fields extends object,
  Roles extends object,
> = TypeToken<Id> & SnapshotCodecs<Complete> &
  Fields &
  Roles & {
    readonly name: string;
    readonly roles: Roles;
    readonly valueType: Exclude<ScalarValueType, "long"> | "integer" | null;
    readonly create: CreateFactory;
    readonly reference: ReferenceFactory;
    readonly encodeAttribute: (value: Complete, options?: CanonicalCodecOptions) => Uint8Array;
    readonly decodeAttribute: (bytes: Uint8Array, options?: CanonicalCodecOptions) => Complete;
    readonly encodeCreate: (value: Complete, options?: CanonicalCodecOptions) => Uint8Array;
    readonly decodeCreate: (bytes: Uint8Array, options?: CanonicalCodecOptions) => Complete;
    readonly encodeReference: (value: FactoryResult<ReferenceFactory>, options?: CanonicalCodecOptions) => Uint8Array;
    readonly decodeReference: (bytes: Uint8Array, options?: CanonicalCodecOptions) => FactoryResult<ReferenceFactory>;
    readonly manager: (
      connection: RuntimeProjectionConnection,
    ) => ProjectedModelManager<Complete>;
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

interface ModelDefinition<
  Id extends string,
  Fields extends object,
  Roles extends object,
> {
  readonly typeKey: Id;
  readonly id: unknown;
  readonly name: string;
  readonly valueType: ScalarValueType | null;
  readonly fields: Fields;
  readonly roles: Roles;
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
type ProjectedFacadeProof = NonNullable<
  Parameters<NativeProjectedManager["insertProjected"]>[1][number]
>;
const projectedFacadeProofs = new WeakMap<object, ProjectedFacadeProof>();

const fieldTokenStates = new WeakMap<
  object,
  FieldTokenDefinition<string, string>
>();
const roleTokenStates = new WeakMap<
  object,
  RoleTokenDefinition<string, string>
>();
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
  // A host value of another domain has no wire; the native check refuses it.
  const wire = matchesScalar(value, valueType) ? scalarToWire(valueType, value) : { valueType, value: null };
  return JSON.parse(requireProjection().validateAttributeValueJson(typeKey, JSON.stringify(wire), owns, check)) as ScalarWire;
}

/** A field's declaring ownership, `{owner, attribute}`, as a plan writes it: an inherited field's owner is a supertype. */
function fieldOwns(field: FieldTokenDefinition<string, string>): string {
  const declaring = (field.metadata as { readonly declaring_id?: unknown } | null)?.declaring_id;
  return declaring === undefined ? fieldIdentity(field) : JSON.stringify(declaring);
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

export function defineFieldToken<
  Owner extends string,
  Attribute extends string,
  Value,
  Scalar = unknown,
>(
  definition: FieldTokenDefinition<Owner, Attribute>,
): FieldToken<Owner, Attribute, Value, Scalar> {
  const token = planFieldToken<Scalar, typeof definition & { kind: "field" }, QueryDomain<Value>>({ kind: "field", ...definition }) as FieldToken<
    Owner,
    Attribute,
    Value,
    Scalar
  >;
  fieldTokenStates.set(token, definition);
  return Object.freeze(token);
}

export function defineRoleToken<
  Owner extends string,
  Role extends string,
  Player,
  SubtypeRoot = Player,
>(
  definition: RoleTokenDefinition<Owner, Role>,
): RoleToken<Owner, Role, Player, SubtypeRoot> {
  const token = { kind: "role", ...definition } as RoleToken<
    Owner,
    Role,
    Player,
    SubtypeRoot
  >;
  roleTokenStates.set(token, definition);
  return Object.freeze(token);
}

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
      return retainDecodedSnapshot(projection, hydrateProjectedValue(wire, exact ? typeKey : undefined) as Row);
    },
  };
}

export function defineModel<
  Id extends string,
  Complete,
  CreateFactory,
  ReferenceFactory,
  Fields extends object,
  Roles extends object,
  Authoring extends object = {},
>(
  definition: ModelDefinition<Id, Fields, Roles>,
  authoring?: (token: ModelToken<Id, Complete, CreateFactory, ReferenceFactory, Fields, Roles>) => Authoring,
): ModelToken<Id, Complete, CreateFactory, ReferenceFactory, Fields, Roles> & Authoring {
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
          const field = fieldTokenStates.get((definition.fields as Readonly<Record<string, object>>)[member.name]!);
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
      roles: Object.freeze(definition.roles),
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
    Object.freeze(definition.fields),
    definition.roles,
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
  Object.defineProperty(token, "manager", {
    enumerable: true,
    value: (
      connection: RuntimeProjectionConnection,
    ): ProjectedModelManager<Complete> =>
      projectedManager(definition.typeKey, connection),
  });
  const modelToken = token as ModelToken<
    Id,
    Complete,
    CreateFactory,
    ReferenceFactory,
    Fields,
    Roles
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
  if (authoring !== undefined) Object.assign(modelToken, authoring(modelToken));
  Object.freeze(modelToken);
  return modelToken as typeof modelToken & Authoring;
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
  const field = fieldTokenStates.get(token);
  if (field === undefined) {
    throw tableError("internal_failure", `native projected wire has an invalid field token for ${name}`);
  }
  const attributeTypeKey = attributeTypeKeys.get(field.attribute);
  if (attributeTypeKey === undefined) {
    throw tableError("internal_failure", `native projected wire has no attribute model for ${name}`);
  }
  return attributeTypeKey;
}

function validateProjectedBatchField(
  definition: RuntimeModelDefinition,
  name: string,
  value: unknown,
): void {
  if (value === null) {
    return;
  }
  const attributeTypeKey = fieldAttributeTypeKey(definition.fields, name);
  const values: readonly unknown[] = Array.isArray(value) ? value : [value];
  for (const candidate of values) {
    assertRecord(candidate, name);
    if (
      candidate["__typebridgeModel"] !== attributeTypeKey ||
      candidate["__typebridgeForm"] !== "complete" ||
      Object.getOwnPropertyDescriptor(candidate, COMPLETE_BRAND)?.value !==
        attributeTypeKey
    ) {
      throw new TypeError(`${name} is not the field's exact attribute value`);
    }
  }
}

function hydrateProjectedBatchValue(
  wire: ProjectedWire,
  expectedTypeKey?: string,
): object {
  if (expectedTypeKey !== undefined && wire.typeKey !== expectedTypeKey) {
    throw new TypeError(
      "native projected wire returned a different concrete type",
    );
  }
  const definition = runtimeModels.get(wire.typeKey)?.definition;
  if (definition === undefined) {
    throw new TypeError(
      "native projected wire references an unregistered model",
    );
  }
  if (definition.valueType !== null) {
    if (
      wire.form !== "complete" ||
      wire.iid !== null ||
      wire.value === null ||
      wire.value.valueType !== definition.valueType ||
      Object.keys(wire.values).length !== 0
    ) {
      throw new TypeError("native attribute wire has an invalid shape");
    }

    const result: Record<string | symbol, unknown> = {
      __typebridgeModel: wire.typeKey,
      __typebridgeForm: "complete",
      iid: null,
    };
    installAttributeScalar(result, wire.value);
    Object.defineProperty(result, COMPLETE_BRAND, {
      value: wire.typeKey,
    });
    defineDeletedState(result);
    return Object.freeze(result);
  }
  if (wire.value !== null) {
    throw new TypeError("native thing wire has an invalid scalar value");
  }
  const names =
    wire.form === "complete"
      ? definition.completeMembers.map((member) => member.name)
      : definition.referenceKeys;
  const receivedNames = Object.keys(wire.values);
  if (
    receivedNames.length !== names.length ||
    names.some((name) => !Object.hasOwn(wire.values, name))
  ) {
    throw new TypeError("native projected wire has an inexact member set");
  }
  const values: Record<string, unknown> = {};
  for (const name of names) {
    values[name] = hydrateProjectedBatchMember(wire.values[name]);
  }
  if (wire.form === "reference") {
    if (wire.iid === null) {
      throw new TypeError("native reference wire has no IID");
    }
    for (const name of definition.referenceKeys) {
      const value = values[name];
      if (value === null || Array.isArray(value)) {
        throw new TypeError(`native reference key ${name} is not scalar`);
      }
      validateProjectedBatchField(definition, name, value);
    }
    const result: Record<string | symbol, unknown> = {
      __typebridgeModel: wire.typeKey,
      __typebridgeForm: "reference",
      iid: new Iid(wire.iid),
      ...values,
    };
    Object.defineProperty(result, REFERENCE_BRAND, {
      value: wire.typeKey,
    });
    defineDeletedState(result);
    return Object.freeze(result);
  }
  if (wire.iid === null) {
    throw new TypeError("native complete thing wire has no IID");
  }
  const result: Record<string | symbol, unknown> = {
    __typebridgeModel: wire.typeKey,
    __typebridgeForm: "complete",
    iid: new Iid(wire.iid),
  };
  for (const member of definition.completeMembers) {
    const value = values[member.name];
    validateMultiplicity(member.name, value, member.multiplicity);
    if (member.accepted !== undefined) {
      validateAccepted(member.name, value, member.accepted);
    }
    if (Object.hasOwn(definition.fields, member.name)) {
      validateProjectedBatchField(definition, member.name, value);
    }
    result[member.name] =
      value === null
        ? member.multiplicity.container === "sequence"
          ? Object.freeze([])
          : null
        : Array.isArray(value)
          ? Object.freeze([...value])
          : value;
  }
  Object.defineProperty(result, COMPLETE_BRAND, {
    value: wire.typeKey,
  });
  defineDeletedState(result);
  return Object.freeze(result);
}

function hydrateProjectedBatchMember(value: unknown): unknown {
  if (value === null) {
    return null;
  }
  if (Array.isArray(value)) {
    return Object.freeze(
      value.map((item) =>
        hydrateProjectedBatchValue(parseProjectedWire(item)),
      ),
    );
  }
  return hydrateProjectedBatchValue(parseProjectedWire(value));
}

function hydrateProjectedBatchWire<Complete>(
  wire: ProjectedWire,
  expectedTypeKey: string,
  rootProof: () => ProjectedFacadeProof,
  roleProof: (roleName: string, playerIndex: number) => ProjectedFacadeProof,
): Complete {
  return retainProjectedProofs(
    wire,
    hydrateProjectedBatchValue(wire, expectedTypeKey),
    rootProof,
    roleProof,
  ) as Complete;
}

function retainProjectedProofs(
  wire: ProjectedWire,
  hydrated: unknown,
  rootProof: () => ProjectedFacadeProof,
  roleProof: (roleName: string, playerIndex: number) => ProjectedFacadeProof,
): object {
  assertRecord(hydrated, "ordered projected hydration");
  const entry = runtimeModels.get(wire.typeKey);
  if (entry === undefined || wire.form !== "complete") {
    throw new TypeError("ordered projected result has no complete root model");
  }
  const retained: [object, ProjectedFacadeProof][] = [];
  for (const member of entry.definition.completeMembers) {
    if (member.accepted === undefined) continue;
    const nested = hydrated[member.name];
    if (nested === undefined || nested === null) continue;
    const values: readonly unknown[] = Array.isArray(nested) ? nested : [nested];
    values.forEach((candidate, index) => {
      assertRecord(candidate, `ordered hydrated role ${member.name}`);
      retained.push([candidate, roleProof(member.name, index)]);
    });
  }
  retained.push([hydrated, rootProof()]);
  for (const [facade, proof] of retained) {
    projectedFacadeProofs.set(facade, proof);
  }
  return hydrated;
}

const materializeProjectedBatch: NonNullable<
  Parameters<typeof installRuntimeProjection>[0]["projectedBatchMaterializer"]
> = (typeKey, ordinal, json, authority): object => {
  const wire = parseProjectedWire(JSON.parse(json) as unknown);
  return hydrateProjectedBatchWire<object>(
    wire,
    typeKey,
    () => Object.freeze({
      kind: "root" as const,
      authority,
      row: ordinal,
    }),
    (roleName, playerIndex) => Object.freeze({
      kind: "role" as const,
      authority,
      row: ordinal,
      roleName,
      playerIndex,
    }),
  );
};

/** @internal Install exact native evidence after every generated model token is linked. */

function projectedManager<Complete>(
  typeKey: string,
  connection: RuntimeProjectionConnection,
): ProjectedModelManager<Complete> {
  const projection = installedProjection;
  if (projection === null) {
    throw tableError("internal_failure", "generated runtime projection is not installed");
  }
  return orderedProjectedManagerForNative(
    typeKey,
    projectedManagerNativeCall(() => projection.manager(typeKey, connection)),
  );
}

const deletedSnapshotProofs = new WeakMap<object, NativeProjectedValueEnvelope>();
function snapshotDeleted(value: object): boolean {
  const envelope = deletedSnapshotProofs.get(value);
  if (envelope !== undefined) return envelope.deleted;
  const proof = projectedFacadeProofs.get(value);
  if (proof === undefined || !("kind" in proof)) return false;
  return proof.kind === "root" ? projectedBatchDeleted(proof.authority, proof.row)
    : projectedBatchDeleted(proof.authority, proof.row, proof.roleName, proof.playerIndex);
}

function defineDeletedState(value: Record<string | symbol, unknown>): void {
  Object.defineProperty(value, "deleted", { enumerable: true, get: () => snapshotDeleted(value) });
}

function retainDeletedSnapshot<Complete>(value: Complete, envelope: NativeProjectedValueEnvelope): Complete {
  assertRecord(value, "deleted snapshot");
  deletedSnapshotProofs.set(value, envelope);
  return value;
}

function requireLiveSnapshot(value: unknown): void {
  if (value !== null && typeof value === "object" && snapshotDeleted(value)) {
    throw tableError("thing_deleted");
  }
}

function iidText(iid: Iid): string {
  if (!(iid instanceof Iid)) throw new TypeError("IID arguments require Iid values");
  return iid.toString();
}

function lowerManagerFilterValue(value: unknown): unknown {
  if (value instanceof Iid) return iidText(value);
  if (Array.isArray(value)) {
    return value.map(lowerManagerFilterValue);
  }
  if (isProjectedModelValue(value)) {
    return lowerProjectedValue(value);
  }
  if (
    value === null ||
    typeof value === "string" ||
    typeof value === "boolean"
  ) {
    return value;
  }
  if (typeof value === "number" && Number.isFinite(value)) {
    return value;
  }
  throw new TypeError(
    "projected manager filter values must be finite JSON scalars, generated model values, or arrays of those values",
  );
}

function isProjectedModelValue(value: unknown): value is object {
  return (
    typeof value === "object" && value !== null && "__typebridgeModel" in value
  );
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

declare const SELECTION_BRAND: unique symbol;
declare const BOUND_VAR_BRAND: unique symbol;
declare const BOUND_FIELD_BRAND: unique symbol;
declare const BOUND_ROLE_BRAND: unique symbol;
declare const PREDICATE_BRAND: unique symbol;
declare const ORDER_BRAND: unique symbol;
declare const AGGREGATE_BRAND: unique symbol;

declare const ABSTRACT_QUERY_MODEL: unique symbol;
declare const QUERY_MEMBERS: unique symbol;

type BoundMembers<Tokens extends object, Model extends object> = {
  readonly [K in keyof Tokens]: Tokens[K] extends FieldToken<infer _O, infer _A, infer Value>
    ? BoundField<Value, Model>
    : Tokens[K] extends RoleToken<infer _O, infer _R, infer Player extends object, infer Root extends object>
      ? BoundRole<Player, Root>
      : never;
};

/** A generated model token accepted by the package-local query facade. */
export type QueryModelToken<
  Id extends string,
  Complete extends object,
  Abstract extends boolean = boolean,
  Members extends object = {},
> = TypeToken<Id> & {
  readonly [ABSTRACT_QUERY_MODEL]?: Abstract;
  readonly [QUERY_MEMBERS]?: Members;
  readonly __complete?: Complete;
};

/** Covariant output-only view of one generated query selection. */
export interface Selection<out Output> {
  readonly [SELECTION_BRAND]: () => Output;
}

/** One immutable package-local boolean predicate. */
export interface Predicate {
  readonly [PREDICATE_BRAND]: true;
  and(other: Predicate): Predicate;
  or(other: Predicate): Predicate;
  not(): Predicate;
}

/**
 * One immutable package-local ordering term. `Owner` is the model of the
 * binding whose field it orders; `Query.sort` accepts only selected owners.
 */
export interface QueryOrder<out Owner = unknown> {
  readonly [ORDER_BRAND]: () => Owner;
}

/** One immutable typed reducer term over a query's distinct-root stream. */
export interface Aggregate<out Output> {
  readonly [AGGREGATE_BRAND]: () => Output;
}

type ModelTypeKey<Model extends object> =
  Model extends CompleteFacet<infer Id> ? Id : never;
export type QueryMatchMode = "exact" | "subtypes";
type RoleBindingCompatibility<
  Actual extends object,
  Mode extends QueryMatchMode,
  Player extends object,
  SubtypeRoot extends object,
> = Mode extends "subtypes"
  ? Actual extends SubtypeRoot
    ? object
    : never
  : Actual extends Player
    ? object
    : never;

type PredicateInput<Value> = Value | AttributeDomain<Value> |
  (QueryDomain<Value> extends "Date" | "DateTime" | "DateTimeTz" ? Date | string : never);

/**
 * One generated field token bound to one exact generated model variable.
 * `Owner` is that variable's model.
 */
export interface BoundField<Value, out Owner = unknown> {
  readonly [BOUND_FIELD_BRAND]: (value: Value) => Value;
  eq(value: PredicateInput<Value> | BoundField<Value>): Predicate;
  eqField<Other extends SameQueryDomain<Value>>(
    field: BoundField<Other>,
  ): Predicate;
  ne(value: PredicateInput<Value> | BoundField<Value>): Predicate;
  neField<Other extends SameQueryDomain<Value>>(
    field: BoundField<Other>,
  ): Predicate;
  gt(this: OrderedField<Value>, value: PredicateInput<Value> | BoundField<Value>): Predicate;
  gtField<Other extends SameQueryDomain<Value>>(
    this: OrderedField<Value>,
    field: BoundField<Other>,
  ): Predicate;
  ge(this: OrderedField<Value>, value: PredicateInput<Value> | BoundField<Value>): Predicate;
  geField<Other extends SameQueryDomain<Value>>(
    this: OrderedField<Value>,
    field: BoundField<Other>,
  ): Predicate;
  lt(this: OrderedField<Value>, value: PredicateInput<Value> | BoundField<Value>): Predicate;
  ltField<Other extends SameQueryDomain<Value>>(
    this: OrderedField<Value>,
    field: BoundField<Other>,
  ): Predicate;
  le(this: OrderedField<Value>, value: PredicateInput<Value> | BoundField<Value>): Predicate;
  leField<Other extends SameQueryDomain<Value>>(
    this: OrderedField<Value>,
    field: BoundField<Other>,
  ): Predicate;
  contains(this: TextField<Value>, value: PredicateInput<Value>): Predicate;
  startsWith(this: TextField<Value>, value: PredicateInput<Value>): Predicate;
  endsWith(this: TextField<Value>, value: PredicateInput<Value>): Predicate;
  like(this: TextField<Value>, value: PredicateInput<Value>): Predicate;
  isPresent(): Predicate;
  isMissing(): Predicate;
  asc(): QueryOrder<Owner>;
  desc(): QueryOrder<Owner>;
}

type OrderedQueryDomain = "Integer" | "Double" | "Date" | "DateTime" | "DateTimeTz" | "Decimal";
type OrderedField<Value> = [QueryDomain<Value>] extends [OrderedQueryDomain] ? BoundField<Value> : never;
type TextField<Value> = [QueryDomain<Value>] extends ["String"] ? BoundField<Value> : never;
type QueryDomain<Value> =
  [Value] extends [never] ? "Unvalued" :
  unknown extends Value ? string :
  Value extends QueryAttribute<infer Domain> ? Domain : "Unvalued";
type SameQueryDomain<Value> = { readonly value: AttributeDomain<Value> } & QueryAttribute<QueryDomain<Value>>;
type AttributeDomain<Value> = Value extends { readonly value: infer Domain }
  ? Domain
  : never;

/** One generated role token bound to one exact generated relation variable. */
export interface BoundRole<
  in out Player extends object,
  in out SubtypeRoot extends object = Player,
> {
  readonly [BOUND_ROLE_BRAND]: (
    player: Player,
    subtypeRoot: SubtypeRoot,
  ) => readonly [Player, SubtypeRoot];
  links<Actual extends object, Mode extends QueryMatchMode>(
    player: BoundVar<Actual, Mode> &
      RoleBindingCompatibility<Actual, Mode, Player, SubtypeRoot>,
  ): Predicate;
}

/** A singular generated model selection. */
export interface BoundVar<
  in out Model extends object,
  out Mode extends QueryMatchMode = QueryMatchMode,
> extends Selection<Model> {
  readonly [BOUND_VAR_BRAND]: (model: Model) => readonly [Model, Mode];
  field<Owner extends string, Attribute extends string, Value>(
    token: FieldToken<Owner, Attribute, Value> &
      (Owner extends ModelTypeKey<Model> ? object : never),
  ): BoundField<Value, Model>;
  role<
    Owner extends string,
    Role extends string,
    Player extends object,
    SubtypeRoot extends object,
  >(
    token: RoleToken<Owner, Role, Player, SubtypeRoot> &
      (Owner extends ModelTypeKey<Model> ? object : never),
  ): BoundRole<Player, SubtypeRoot>;
  iid(iid: Iid): Predicate;
  iidIn(iids: readonly Iid[]): Predicate;
  collect(): Collected<Model>;
}

/** A persistent collection selection over one generated model variable. */
export interface Collected<in out Model extends object> extends Selection<
  readonly Model[]
> {
  distinct(distinct?: boolean): Collected<Model>;
  sort(order: QueryOrder<Model>): Collected<Model>;
}

/** A bounded row window; numbers must be safe integers. */
export interface RowsOptions {
  readonly offset?: number | bigint;
  readonly limit: number | bigint;
}

export interface PageOptions extends RowsOptions {
  readonly includeTotal?: boolean;
}

/** Immutable distinct-root query page. */
export interface Page<out Item> {
  readonly items: readonly Item[];
  readonly offset: bigint;
  readonly limit: bigint;
  readonly total: bigint | null;
}

type AttributeScalar<Value> = Value extends { readonly value: infer Scalar }
  ? Scalar
  : never;
type NumericField<Value> =
  AttributeScalar<Value> extends bigint | number ? BoundField<Value> : never;
type NumericOutput<Value> = Extract<AttributeScalar<Value>, bigint | number>;
type AggregateOutput<Term> =
  Term extends Aggregate<infer Output> ? Output : never;
export type AggregateOutputs<Terms extends readonly Aggregate<unknown>[]> =
  Readonly<{
    [Index in keyof Terms]: AggregateOutput<Terms[Index]>;
  }>;

type SelectionOutput<Value> =
  Value extends Selection<infer Output> ? Output : never;
type PositionalOutput<Selections extends readonly Selection<unknown>[]> =
  Selections extends readonly [Selection<infer Only>]
    ? Only
    : {
        readonly [Index in keyof Selections]: SelectionOutput<
          Selections[Index]
        >;
      };
type NamedOutput<Shape extends Readonly<Record<string, Selection<unknown>>>> =
  Readonly<{
    [Key in keyof Shape]: SelectionOutput<Shape[Key]>;
  }>;
type AtMostSixteen<Values extends readonly unknown[]> =
  Values extends readonly [
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    unknown,
    ...unknown[],
  ]
    ? never
    : Values;
type QuerySlotCount =
  | 1
  | 2
  | 3
  | 4
  | 5
  | 6
  | 7
  | 8
  | 9
  | 10
  | 11
  | 12
  | 13
  | 14
  | 15
  | 16;
type UnionToIntersection<Union> = (
  Union extends unknown ? (value: Union) => void : never
) extends (value: infer Intersection) => void
  ? Intersection
  : never;
type LastUnionMember<Union> =
  UnionToIntersection<
    Union extends unknown ? () => Union : never
  > extends () => infer Last
    ? Last
    : never;
type UnionToTuple<Union, Last = LastUnionMember<Union>> = [Union] extends [
  never,
]
  ? []
  : [...UnionToTuple<Exclude<Union, Last>>, Last];
type NamedSelectionInput<
  Shape extends Readonly<Record<string, Selection<unknown>>>,
> = keyof Shape extends never
  ? never
  : string extends keyof Shape
    ? never
    : Exclude<keyof Shape, string> extends never
      ? UnionToTuple<
          Extract<keyof Shape, string>
        >["length"] extends QuerySlotCount
        ? Shape
        : never
      : never;

type NativeRole = ReturnType<RuntimeProjectionMatchBinding["roleOwnedBy"]>;
interface SelectionState {
  readonly handle: RuntimeProjectionMatchSelection;
  readonly projection: InstalledRuntimeProjection;
  readonly modelTypeKey: string;
  readonly collection: boolean;
}
interface BoundVarState extends SelectionState {
  readonly binding: RuntimeProjectionMatchBinding;
  readonly matchMode: QueryMatchMode;
}
interface BoundFieldState {
  readonly name: string;
  readonly handle: RuntimeProjectionMatchField;
  readonly projection: InstalledRuntimeProjection;
  readonly attributeTypeKey: string;
  /** The binding the field was resolved against. */
  readonly binding: RuntimeProjectionMatchBinding;
}
interface BoundRoleState {
  readonly handle: NativeRole;
  readonly projection: InstalledRuntimeProjection;
  readonly acceptedPlayers: ReadonlySet<string>;
}

const selectionStates = new WeakMap<object, SelectionState>();
const boundVarStates = new WeakMap<object, BoundVarState>();
const boundFieldQueryStates = new WeakMap<object, BoundFieldState>();
const boundRoleQueryStates = new WeakMap<object, BoundRoleState>();
const predicateQueryStates = new WeakMap<
  object,
  Readonly<{
    handle: RuntimeProjectionMatchPredicate;
    projection: InstalledRuntimeProjection;
  }>
>();
const orderQueryStates = new WeakMap<
  object,
  Readonly<{
    handle: RuntimeProjectionMatchOrder;
    projection: InstalledRuntimeProjection;
  }>
>();

interface ReductionOutputSpec {
  readonly kind: "count" | "long" | "double";
  readonly optional: boolean;
}

interface AggregateState {
  readonly reducer: RuntimeProjectionReduction;
  readonly input: RuntimeProjectionMatchField | null;
  readonly projection: InstalledRuntimeProjection | null;
  /** The counted root binding; `null` for field reducers. */
  readonly binding: RuntimeProjectionMatchBinding | null;
  readonly output: ReductionOutputSpec;
}

const aggregateQueryStates = new WeakMap<object, AggregateState>();

class AggregateValue<Output> implements Aggregate<Output> {
  declare readonly [AGGREGATE_BRAND]: () => Output;

  constructor(state: AggregateState) {
    aggregateQueryStates.set(this, Object.freeze(state));
    Object.freeze(this);
  }
}

function fieldAggregate<Value, Output>(
  reducer: Exclude<RuntimeProjectionReduction, "count">,
  field: NumericField<Value>,
  optional: boolean,
  forceDouble = false,
): Aggregate<Output> {
  const state = boundFieldState(field);
  const valueType = runtimeModels.get(state.attributeTypeKey)?.definition
    .valueType;
  if (valueType !== "long" && valueType !== "double") {
    throw new TypeError("generated reductions require a long or double field");
  }
  return new AggregateValue<Output>({
    reducer,
    input: state.handle,
    projection: state.projection,
    binding: null,
    output: Object.freeze({
      kind: forceDouble || valueType === "double" ? "double" : "long",
      optional,
    }),
  });
}

/**
 * Count the query root's distinct identities. The binding must be the
 * query's selected root; a reduction refuses any other before I/O.
 */
export function count<Model extends object>(
  binding: BoundVar<Model>,
): Aggregate<bigint> {
  const root = boundVarState(binding);
  return new AggregateValue<bigint>({
    reducer: "count",
    input: null,
    projection: root.projection,
    binding: root.binding,
    output: Object.freeze({ kind: "count", optional: false }),
  });
}

/** The total of one numeric field; zero on an empty ungrouped stream. */
export function sum<Value>(
  field: NumericField<Value>,
): Aggregate<NumericOutput<Value>> {
  return fieldAggregate<Value, NumericOutput<Value>>("sum", field, false);
}

/** The smallest value of one numeric field; `null` when none. */
export function min<Value>(
  field: NumericField<Value>,
): Aggregate<NumericOutput<Value> | null> {
  return fieldAggregate<Value, NumericOutput<Value> | null>("min", field, true);
}

/** The largest value of one numeric field; `null` when none. */
export function max<Value>(
  field: NumericField<Value>,
): Aggregate<NumericOutput<Value> | null> {
  return fieldAggregate<Value, NumericOutput<Value> | null>("max", field, true);
}

/** The arithmetic mean of one numeric field; `null` when none. */
export function mean<Value>(
  field: NumericField<Value>,
): Aggregate<number | null> {
  return fieldAggregate<Value, number | null>("mean", field, true, true);
}

/** The median of one numeric field; `null` when none. */
export function median<Value>(
  field: NumericField<Value>,
): Aggregate<number | null> {
  return fieldAggregate<Value, number | null>("median", field, true, true);
}

/** The sample standard deviation of one numeric field; `null` when undefined. */
export function std<Value>(
  field: NumericField<Value>,
): Aggregate<number | null> {
  return fieldAggregate<Value, number | null>("std", field, true, true);
}

function requireProjection(): InstalledRuntimeProjection {
  if (installedProjection === null) {
    throw tableError("internal_failure", "generated runtime projection is not installed");
  }
  return installedProjection;
}

const planDefinitions = new WeakMap<object, PlanModelAuthoring<unknown>>();

function encodePlanScalar(kind: Exclude<ScalarValueType, "long"> | "integer" | "iid", value: unknown): unknown {
  if (kind === "iid") {
    iidText(value as Iid);
    return value;
  }
  const wire = scalarToWire(kind === "integer" ? "long" : kind, value);
  return kind === "integer" || kind === "double" ? value : wire.value;
}

/** @internal Reuse the installed model's identities and scalar codec. */
function hydrateAuthoredPlanModel<Model>(envelope: NativeProjectedValueEnvelope): Model {
  const wire = parseProjectedWire(JSON.parse(envelope.json) as unknown);
  const value = hydrateProjectedBatchWire<Model>(wire, wire.typeKey, () => envelope.rootProof(), (role, index) => envelope.roleProof(role, index));
  return retainDeletedSnapshot(value, envelope);
}

export function planDefinition<Model>(token: object): PlanModelAuthoring<Model> {
  const cached = planDefinitions.get(token);
  if (cached !== undefined) return cached as PlanModelAuthoring<Model>;
  const entry = [...runtimeModels.values()].find((entry) => entry.token === token);
  if (entry === undefined) throw new TypeError("plan model is not registered by this package");
  const fields: Record<string, PlanModelAuthoring<Model>["fields"][string]> = {};
  for (const [name, issued] of Object.entries(entry.definition.fields) as [string, object][]) {
    const field = fieldTokenStates.get(issued);
    if (field === undefined) throw new TypeError("plan field is not issued by this package");
    const label: unknown = JSON.parse(field.attribute);
    if (typeof label !== "string") throw new TypeError("plan field has no attribute identity");
    const kind = runtimeModels.get(JSON.stringify({ kind: "attribute", label }))?.definition.valueType;
    if (kind === undefined || kind === null) throw new TypeError("plan field has no scalar domain");
    const planKind = kind === "long" ? "integer" : kind;
    fields[name] = { token: issued as FieldToken<string, string, unknown>, kind: planKind, site: label, encode: (value) => encodePlanScalar(planKind, value) };
  }
  const roles = (Object.entries(entry.definition.roles) as [string, object][]).map(([name, issued]) => {
    const role = roleTokenStates.get(issued);
    if (role === undefined) throw new TypeError("plan role is not issued by this package");
    return { name, token: issued as RoleToken<string, string, unknown>, role: role.role, required: false };
  });
  const definition: PlanModelAuthoring<Model> = {
    model: entry.token,
    projection: requireProjection,
    isFieldToken: (token) => fieldTokenStates.has(token),
    fields,
    roles,
    authority: () => {
      if (installedQueryAuthority === null) throw new TypeError("generated schema authority is not installed");
      return installedQueryAuthority;
    },
    decode: (_plan, _json, projection) => {
      if (projection?.models === undefined || projection.models === null) throw new TypeError("model results require the core's committed projection proof");
      return projection.models.map((envelope) => hydrateAuthoredPlanModel<Model>(envelope));
    },
    decodeRows: (projection) => {
      if (projection.rows === undefined || projection.rows === null) throw new TypeError("model tuples require the core's committed projection proof");
      return projection.rows.map((row) => row.map((cell, column) => {
        if (cell.model !== undefined && cell.model !== null) return hydrateAuthoredPlanModel(cell.model);
        if (cell.scalar !== undefined && cell.scalar !== null) return scalarFromWire(JSON.parse(cell.scalar) as ScalarWire, column);
        throw new TypeError("the core projection returned no tuple cell");
      }));
    },
    decodeScalars: (plan, json) => (JSON.parse(plan.scalarRowsJson(json)) as ScalarWire[][]).map((row) => row.map(scalarFromWire)),
    encodeScalar: encodePlanScalar,
  };
  planDefinitions.set(token, definition);
  return definition;
}

/** @internal Resolve the two generated match overloads without schema inference. */
export function planModelMatch<Model, H extends PlanHandle<Model>>(
  definition: PlanModelAuthoring<Model>,
  HandleClass: new (recording: ConstructorParameters<typeof PlanHandle<Model>>[0], thing: ConstructorParameters<typeof PlanHandle<Model>>[1], definition: PlanModelAuthoring<Model>) => H,
  key: string | null,
  input: unknown,
  subtypes: boolean,
): H {
  if (input === undefined) return planMatch(definition, HandleClass, {}, { subtypes });
  if (input !== null && typeof input === "object" && !(input instanceof Date) && !(input instanceof PlanInput) && !(input instanceof PlanValue)) {
    assertRecord(input, "plan match fields");
    return planMatch(definition, HandleClass, input, { subtypes });
  }
  if (key === null) throw new TypeError("this model requires named match fields");
  return planMatch(definition, HandleClass, {}, { subtypes, key: [key, input] });
}

/** @internal Separate scalar ownership inputs from nominal role handles. */
export function planModelInsert<Model>(definition: PlanModelAuthoring<Model>, input: object, put: boolean): Plan<Model[]> {
  assertRecord(input, "plan insert fields and players");
  const fields: Record<string, unknown> = {};
  const players: Record<string, PlanHandle<unknown> | readonly PlanHandle<unknown>[] | undefined> = {};
  for (const [name, value] of Object.entries(input)) {
    if (Object.hasOwn(definition.fields, name)) fields[name] = value;
    else if (definition.roles.some((role) => role.name === name)) players[name] = value as PlanHandle<unknown> | readonly PlanHandle<unknown>[] | undefined;
    else throw new TypeError(`unknown plan member ${name}`);
  }
  return planInsert(definition, fields, players, put);
}

// ---- Step values: the generated models of `steps.ts`.

type StepCell = readonly unknown[];
type StepConstructor = new (cell: StepCell) => object;

/** Plan value type of an attribute model. */
function stepKind(typeKey: string): string {
  const valueType = runtimeModels.get(typeKey)?.definition.valueType;
  if (valueType === undefined || valueType === null) throw tableError("internal_failure", "step field has no scalar domain");
  return valueType === "long" ? "integer" : valueType;
}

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
  fields: (value, typeKey) => {
    const wire = lowerProjectedValue(value);
    if (wire.typeKey !== typeKey || wire.form !== "complete") {
      throw new TypeError("insert and put take a complete model of their own type");
    }
    const { fields, roles } = runtimeModels.get(typeKey)!.definition;
    // A relation's players are named, never taken from a model: name them.
    if (Object.keys(roles).length !== 0) throw new TypeError("insert and put take a whole model of an entity only");
    const inputs: Record<string, unknown> = {};
    for (const [name, member] of Object.entries(wire.values)) {
      if (member === null || !Object.hasOwn(fields, name)) continue;
      inputs[name] = Array.isArray(member) ? member.map(stepInput) : stepInput(member);
    }
    return inputs;
  },
};

/** A field value's wire as the input a named field takes: an integer as a bigint, never a number. */
function stepInput(member: unknown): unknown {
  const scalar = (member as ProjectedWire).value as ScalarWire;
  if (scalar.valueType === "long") return BigInt(scalar.value as string);
  return scalar.value === "-0" ? -0 : scalar.value;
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
      const { createMembers } = runtimeModels.get(typeKey)!.definition;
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
export type StepModelCodecs<Token, Row> = Pick<Token, Extract<keyof Token, typeof MODEL_CODECS[number]>> & SnapshotCodecs<Row>
  & StepModelJson<Token extends { readonly decodeCreate: (...args: never[]) => infer Complete } ? Complete : never, Row>;
/** The canonical codec and factory of an attribute model. */
export type StepAttributeCodecs<Token> = Pick<Token, Extract<keyof Token, "create" | "encodeAttribute" | "decodeAttribute">>;

function tokenMembers(token: object, names: readonly string[]): Record<string, unknown> {
  return Object.fromEntries(names.map((name) => [name, (token as Record<string, unknown>)[name]]));
}

/** @internal The codecs and factory of a generated attribute token (see `steps.ts`). */
export function __stepAttribute<Token extends object>(token: Token): StepAttributeCodecs<Token> {
  return Object.freeze(tokenMembers(token, ["create", "encodeAttribute", "decodeAttribute"])) as StepAttributeCodecs<Token>;
}

export function __stepModel<Model, Fields, Token extends object, K extends (keyof Fields & string) | null, Self, Concrete extends boolean>(
  token: Token, key: K, concrete: Concrete,
): StepModel<Model, Fields, K, Self, Concrete> & StepModelCodecs<Token, Model> {
  const entry = [...runtimeModels.values()].find((candidate) => candidate.token === token);
  if (entry === undefined) throw tableError("internal_failure", "step model is not registered by this package");
  const fields: Record<string, StepFieldSpec> = {};
  for (const [name, issued] of Object.entries(entry.definition.fields) as [string, object][]) {
    const field = fieldTokenStates.get(issued);
    const attributeType = field === undefined ? undefined : attributeTypeKeys.get(field.attribute);
    if (field === undefined || attributeType === undefined) continue;
    fields[name] = {
      attribute: JSON.parse(field.attribute) as string,
      owns: fieldOwns(field),
      field: fieldIdentity(field),
      kind: stepKind(attributeType),
      attributeType,
    };
  }
  const roles: Record<string, StepRoleSpec> = {};
  for (const [name, issued] of Object.entries(entry.definition.roles) as [string, object][]) {
    const role = roleTokenStates.get(issued);
    if (role !== undefined) roles[name] = { role: role.role };
  }
  const members = {
    ...tokenMembers(token, MODEL_CODECS),
    ...snapshotCodecs<Model>(entry.token.typeKey, false),
    ...stepModelJson(token, entry.token.typeKey),
  };
  return defineStepModel<Model, Fields, K, Self, Concrete>(__stepPackage, {
    type: entry.token.typeKey,
    key,
    concrete,
    fields,
    roles,
  }, members) as StepModel<Model, Fields, K, Self, Concrete> & StepModelCodecs<Token, Model>;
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

function exactModelToken(token: object): RuntimeModelEntry {
  const entry = [...runtimeModels.values()].find(
    (candidate) => candidate.token === token,
  );
  if (entry === undefined) {
    throw new TypeError(
      "generated query requires an exact package model token",
    );
  }
  return entry;
}

function requireSameProjection(
  expected: InstalledRuntimeProjection,
  actual: InstalledRuntimeProjection,
  context: string,
): void {
  if (actual !== expected) {
    throw new TypeError(
      `${context} belongs to another generated package projection`,
    );
  }
}

class PredicateValue implements Predicate {
  declare readonly [PREDICATE_BRAND]: true;

  constructor(
    handle: RuntimeProjectionMatchPredicate,
    projection: InstalledRuntimeProjection,
  ) {
    predicateQueryStates.set(this, { handle, projection });
    Object.freeze(this);
  }

  and(other: Predicate): Predicate {
    const own = predicateState(this);
    const right = predicateState(other);
    requireSameProjection(
      own.projection,
      right.projection,
      "generated predicate",
    );
    return new PredicateValue(coreCall(() => own.handle.and(right.handle)), own.projection);
  }

  or(other: Predicate): Predicate {
    const own = predicateState(this);
    const right = predicateState(other);
    requireSameProjection(
      own.projection,
      right.projection,
      "generated predicate",
    );
    return new PredicateValue(coreCall(() => own.handle.or(right.handle)), own.projection);
  }

  not(): Predicate {
    const own = predicateState(this);
    return new PredicateValue(coreCall(() => own.handle.not()), own.projection);
  }
}

class QueryOrderValue<Owner> implements QueryOrder<Owner> {
  declare readonly [ORDER_BRAND]: () => Owner;

  constructor(
    handle: RuntimeProjectionMatchOrder,
    projection: InstalledRuntimeProjection,
  ) {
    orderQueryStates.set(this, { handle, projection });
    Object.freeze(this);
  }
}

class BoundFieldValue<Value, Owner = unknown> implements BoundField<Value, Owner> {
  declare readonly [BOUND_FIELD_BRAND]: (value: Value) => Value;

  constructor(state: BoundFieldState) {
    boundFieldQueryStates.set(this, state);
    Object.freeze(this);
  }

  eq(value: PredicateInput<Value> | BoundField<Value>): Predicate {
    return this.#compare("equal", value);
  }
  eqField<Other extends SameQueryDomain<Value>>(
    field: BoundField<Other>,
  ): Predicate {
    return this.#compareField("equal", field);
  }
  ne(value: PredicateInput<Value> | BoundField<Value>): Predicate {
    return this.#compare("not_equal", value);
  }
  neField<Other extends SameQueryDomain<Value>>(
    field: BoundField<Other>,
  ): Predicate {
    return this.#compareField("not_equal", field);
  }
  gt(value: PredicateInput<Value> | BoundField<Value>): Predicate {
    return this.#compare("greater_than", value);
  }
  gtField<Other extends SameQueryDomain<Value>>(
    field: BoundField<Other>,
  ): Predicate {
    return this.#compareField("greater_than", field);
  }
  ge(value: PredicateInput<Value> | BoundField<Value>): Predicate {
    return this.#compare("greater_than_or_equal", value);
  }
  geField<Other extends SameQueryDomain<Value>>(
    field: BoundField<Other>,
  ): Predicate {
    return this.#compareField("greater_than_or_equal", field);
  }
  lt(value: PredicateInput<Value> | BoundField<Value>): Predicate {
    return this.#compare("less_than", value);
  }
  ltField<Other extends SameQueryDomain<Value>>(
    field: BoundField<Other>,
  ): Predicate {
    return this.#compareField("less_than", field);
  }
  le(value: PredicateInput<Value> | BoundField<Value>): Predicate {
    return this.#compare("less_than_or_equal", value);
  }
  leField<Other extends SameQueryDomain<Value>>(
    field: BoundField<Other>,
  ): Predicate {
    return this.#compareField("less_than_or_equal", field);
  }
  contains(value: PredicateInput<Value>): Predicate {
    return this.#compare("contains", value);
  }
  startsWith(value: PredicateInput<Value>): Predicate {
    return this.#compare("starts_with", value);
  }
  endsWith(value: PredicateInput<Value>): Predicate {
    return this.#compare("ends_with", value);
  }
  like(value: PredicateInput<Value>): Predicate {
    return this.#compare("regex", value);
  }
  isPresent(): Predicate {
    return this.#presence(true);
  }
  isMissing(): Predicate {
    return this.#presence(false);
  }

  asc(): QueryOrder<Owner> {
    return this.#order("ascending");
  }

  desc(): QueryOrder<Owner> {
    return this.#order("descending");
  }

  #compare(
    operator:
      | "equal"
      | "not_equal"
      | "greater_than"
      | "greater_than_or_equal"
      | "less_than"
      | "less_than_or_equal"
      | "contains"
      | "starts_with"
      | "ends_with"
      | "regex",
    value: PredicateInput<Value> | BoundField<Value>,
  ): Predicate {
    const own = boundFieldState(this);
    const other = boundFieldQueryStates.get(value as object);
    if (other !== undefined) {
      requireSameProjection(
        own.projection,
        other.projection,
        "generated field",
      );
      if (other.attributeTypeKey !== own.attributeTypeKey) {
        throw new TypeError(
          "cross-attribute field comparisons require the explicit *Field method",
        );
      }
      return new PredicateValue(
        coreCall(() => own.handle.compareField(operator, other.handle)),
        own.projection,
      );
    }
    const attribute = runtimeModels.get(own.attributeTypeKey);
    const scalar = attribute?.definition.valueType;
    const create = attribute?.token.create;
    let wire: ProjectedWire;
    try {
      wire = lowerProjectedValue(
        scalar != null && typeof create === "function" && matchesScalar(value, scalar)
          ? create(value)
          : value,
      );
    } catch (cause) {
      throw new TypeError(`field ${own.name} requires its exact attribute wrapper or a valid ${scalar} value`, { cause });
    }
    if (
      wire.typeKey !== own.attributeTypeKey ||
      wire.form !== "complete" ||
      wire.value === null
    ) {
      throw new TypeError(
        `field ${own.name} requires its exact attribute wrapper`,
      );
    }
    const dynamic = JSON.stringify({
      value_type: wire.value.valueType,
      value: wire.value.value,
    });
    return new PredicateValue(
      coreCall(() => own.handle.compareValueJson(operator, dynamic)),
      own.projection,
    );
  }

  #compareField<Other extends { readonly value: AttributeDomain<Value> }>(
    operator:
      | "equal"
      | "not_equal"
      | "greater_than"
      | "greater_than_or_equal"
      | "less_than"
      | "less_than_or_equal",
    field: BoundField<Other>,
  ): Predicate {
    const own = boundFieldState(this);
    const other = boundFieldState(field);
    requireSameProjection(own.projection, other.projection, "generated field");
    return new PredicateValue(
      coreCall(() => own.handle.compareField(operator, other.handle)),
      own.projection,
    );
  }

  #order(
    direction: "ascending" | "descending",
  ): QueryOrder<Owner> {
    const own = boundFieldState(this);
    return new QueryOrderValue<Owner>(
      coreCall(() => own.handle.order(direction)),
      own.projection,
    );
  }

  #presence(present: boolean): Predicate {
    const own = boundFieldState(this);
    return new PredicateValue(coreCall(() => own.handle.presence(present)), own.projection);
  }
}

class BoundRoleValue<
  Player extends object,
  SubtypeRoot extends object,
> implements BoundRole<Player, SubtypeRoot> {
  declare readonly [BOUND_ROLE_BRAND]: (
    player: Player,
    subtypeRoot: SubtypeRoot,
  ) => readonly [Player, SubtypeRoot];

  constructor(state: BoundRoleState) {
    boundRoleQueryStates.set(this, state);
    Object.freeze(this);
  }

  links<Actual extends object, Mode extends QueryMatchMode>(
    player: BoundVar<Actual, Mode> &
      RoleBindingCompatibility<Actual, Mode, Player, SubtypeRoot>,
  ): Predicate {
    const own = boundRoleState(this);
    const target = boundVarState(player);
    requireSameProjection(
      own.projection,
      target.projection,
      "generated role player",
    );
    if (setsDisjoint(own.acceptedPlayers, modelDomainTypeKeys(target))) {
      throw new TypeError(
        "generated role does not accept this projected player type",
      );
    }
    return new PredicateValue(
      coreCall(() => own.handle.connects(target.binding)),
      own.projection,
    );
  }

}

class BoundVarValue<
  Model extends object,
  Mode extends QueryMatchMode,
> implements BoundVar<Model, Mode> {
  declare readonly [SELECTION_BRAND]: () => Model;
  declare readonly [BOUND_VAR_BRAND]: (model: Model) => readonly [Model, Mode];

  constructor(state: BoundVarState, definition: RuntimeModelDefinition) {
    boundVarStates.set(this, state);
    selectionStates.set(this, state);
    for (const [name, token] of Object.entries(definition.fields) as [string, object][]) {
      Object.defineProperty(this, name, { get: () => this.#field(token) });
    }
    for (const [name, token] of Object.entries(definition.roles) as [string, object][]) {
      Object.defineProperty(this, name, { get: () => this.#role(token) });
    }
    Object.freeze(this);
  }

  field<Owner extends string, Attribute extends string, Value>(
    token: FieldToken<Owner, Attribute, Value> &
      (Owner extends ModelTypeKey<Model> ? object : never),
  ): BoundField<Value, Model> {
    return this.#field<Value>(token);
  }

  #field<Value>(token: object): BoundField<Value, Model> {
    const own = boundVarState(this);
    const definition = fieldTokenStates.get(token);
    if (definition === undefined || definition.owner !== own.modelTypeKey) {
      throw new TypeError(
        "generated field token owner does not match the bound model",
      );
    }
    const attributeTypeKey = attributeModelTypeKey(definition.attribute);
    return new BoundFieldValue<Value, Model>({
      name: definition.name,
      handle: coreCall(() =>
        own.binding.fieldOwnedBy(
          own.projection.matchModelType(definition.owner),
          definition.name,
        ),
      ),
      projection: own.projection,
      attributeTypeKey,
      binding: own.binding,
    });
  }

  role<
    Owner extends string,
    Role extends string,
    Player extends object,
    SubtypeRoot extends object,
  >(
    token: RoleToken<Owner, Role, Player, SubtypeRoot> &
      (Owner extends ModelTypeKey<Model> ? object : never),
  ): BoundRole<Player, SubtypeRoot> {
    return this.#role<Player, SubtypeRoot>(token);
  }

  #role<Player extends object, SubtypeRoot extends object>(token: object): BoundRole<Player, SubtypeRoot> {
    const own = boundVarState(this);
    const definition = roleTokenStates.get(token);
    if (definition === undefined || definition.owner !== own.modelTypeKey) {
      throw new TypeError(
        "generated role token owner does not match the bound model",
      );
    }
    return new BoundRoleValue<Player, SubtypeRoot>({
      handle: coreCall(() =>
        own.binding.roleOwnedBy(
          own.projection.matchModelType(definition.owner),
          roleIdentityLabel(definition.role),
        ),
      ),
      projection: own.projection,
      acceptedPlayers: new Set(definition.acceptedPlayers),
    });
  }

  iid(iid: Iid): Predicate {
    const own = boundVarState(this);
    return new PredicateValue(coreCall(() => own.binding.iid(iidText(iid))), own.projection);
  }

  iidIn(iids: readonly Iid[]): Predicate {
    const own = boundVarState(this);
    return new PredicateValue(coreCall(() => own.binding.iidIn(iids.map(iidText))), own.projection);
  }

  collect(): Collected<Model> {
    const own = boundVarState(this);
    return new CollectedValue({
      ...own,
      handle: coreCall(() => own.binding.collect()),
      collection: true,
    });
  }
}

class CollectedValue<Model extends object> implements Collected<Model> {
  declare readonly [SELECTION_BRAND]: () => readonly Model[];

  constructor(state: SelectionState) {
    selectionStates.set(this, state);
    Object.freeze(this);
  }

  distinct(distinct = true): Collected<Model> {
    const own = selectionState(this);
    return new CollectedValue({
      ...own,
      handle: coreCall(() => own.handle.distinct(distinct)),
    });
  }

  sort(order: QueryOrder<Model>): Collected<Model> {
    const own = selectionState(this);
    const term = orderState(order);
    requireSameProjection(own.projection, term.projection, "generated order");
    return new CollectedValue({
      ...own,
      handle: coreCall(() => own.handle.orderBy(term.handle)),
    });
  }
}

interface QueryState {
  readonly handle: RuntimeProjectionMatchQuery;
  readonly projection: InstalledRuntimeProjection;
  /** The session's executor, chosen once from its connection kind. */
  readonly executor: RuntimeProjectionRemote<RuntimeProjectionQueryResult>;
  /** Orders appended by `sort`, handed to `rows`, `first` and `pageBy`. */
  readonly orders: readonly RuntimeProjectionMatchOrder[];
  /** The binding of a one-binding positional selection; otherwise `null`. */
  readonly root: RuntimeProjectionMatchBinding | null;
  /** Bindings attached with `match`, in call order. */
  readonly matched: readonly RuntimeProjectionMatchBinding[];
}
const queryStates = new WeakMap<object, QueryState>();

/** The selected models a query's `sort` may order by: collections excluded. */
type SortOwners<Output> =
  [Output] extends [CompleteFacet<string>]
    ? Output
    : Output extends readonly [unknown, ...unknown[]]
      ? {
          [Index in keyof Output]: [Output[Index]] extends [CompleteFacet<string>]
            ? Output[Index]
            : never;
        }[number]
      : Output extends readonly unknown[]
        ? never
        : {
            [Key in keyof Output]: [Output[Key]] extends [CompleteFacet<string>]
              ? Output[Key]
              : never;
          }[keyof Output];

/** A query over one selected binding: the root of rootless terminals. */
type RootQuery<Connection extends QueryConnection> = Query<
  CompleteFacet<string>,
  Connection
>;

/** A window bound: a bigint, or a number that is a safe integer. */
function windowInteger(value: number | bigint, name: string): bigint {
  if (typeof value === "bigint") return value;
  if (typeof value === "number" && Number.isSafeInteger(value)) {
    return BigInt(value);
  }
  throw new TypeError(`${name} must be a bigint or a safe integer number`);
}

function requireQueryRoot(
  state: QueryState,
  terminal: string,
): RuntimeProjectionMatchBinding {
  if (state.root === null) {
    throw new TypeError(
      `${terminal} requires a query that selects exactly one binding; use the *By form`,
    );
  }
  return state.root;
}

/** Terminal entry points of an executor or of its explainer. */
type QueryTerminals<R> = {
  readonly [Name in keyof RuntimeProjectionExplainer]: (
    ...args: Parameters<RuntimeProjectionExplainer[Name]>
  ) => R;
};

// Each terminal's argument checks, shared by execution and `explain`.
function oneCall<R>(terminals: QueryTerminals<R>, state: QueryState): R {
  return terminals.rows(state.handle, [], 0n, 1n, "exactly_one");
}

function firstCall<R>(terminals: QueryTerminals<R>, state: QueryState): R {
  return terminals.rows(state.handle, [...state.orders], 0n, 1n, "bounded_many");
}

function rowsCall<R>(terminals: QueryTerminals<R>, state: QueryState, options: RowsOptions): R {
  return terminals.rows(
    state.handle,
    [...state.orders],
    windowInteger(options.offset ?? 0n, "offset"),
    windowInteger(options.limit, "limit"),
    "bounded_many",
  );
}

function pageCall<R, Root extends object>(
  terminals: QueryTerminals<R>,
  state: QueryState,
  root: BoundVar<Root>,
  options: PageOptions,
): R {
  const rootState = boundVarState(root);
  requireSameProjection(state.projection, rootState.projection, "generated page root");
  return terminals.page(
    state.handle,
    rootState.binding,
    [...state.orders],
    windowInteger(options.offset ?? 0n, "offset"),
    windowInteger(options.limit, "limit"),
    options.includeTotal ?? false,
  );
}

function countByCall<R, Root extends object>(terminals: QueryTerminals<R>, state: QueryState, root: BoundVar<Root>): R {
  const item = boundVarState(root);
  requireSameProjection(state.projection, item.projection, "generated count root");
  return terminals.count(state.handle, item.binding);
}

function existsByCall<R, Root extends object>(terminals: QueryTerminals<R>, state: QueryState, root: BoundVar<Root>): R {
  const item = boundVarState(root);
  requireSameProjection(state.projection, item.projection, "generated exists root");
  return terminals.exists(state.handle, item.binding);
}

function reduceCall<R>(
  terminals: QueryTerminals<R>,
  state: QueryState,
  root: RuntimeProjectionMatchBinding,
  prepared: ReturnType<typeof prepareAggregateTerms>,
): R {
  return terminals.reduce(state.handle, root, null, prepared.reducers, prepared.inputs);
}

function groupedReduceCall<R>(
  terminals: QueryTerminals<R>,
  state: QueryState,
  grouped: GroupedQueryState,
  prepared: ReturnType<typeof prepareAggregateTerms>,
): R {
  const group = grouped.group;
  return group.kind === "binding"
    ? terminals.reduce(state.handle, grouped.root, group.handle, prepared.reducers, prepared.inputs)
    : group.kind === "field"
      ? terminals.reduceByField(state.handle, grouped.root, group.handle, prepared.reducers, prepared.inputs)
      : terminals.reduceByFields(
          state.handle,
          grouped.root,
          [...group.handles],
          prepared.reducers,
          prepared.inputs,
        );
}

/**
 * Immutable generated query. Composition is synchronous; every terminal
 * returns a promise on every connection kind.
 */
export class Query<out Output, Connection extends QueryConnection = DirectQueryConnection> {
  private constructor(state: QueryState) {
    queryStates.set(this, state);
    Object.freeze(this);
  }

  /** Close only this query value. Ancestors, descendants, and siblings remain usable. */
  close(): void {
    coreCall(() => queryStateUnchecked(this).handle.close());
  }

  /** Whether this query or its owning session has been closed. */
  get isClosed(): boolean {
    return queryStateUnchecked(this).handle.isClosed;
  }

  /** Create an independently closable value-equivalent query. */
  clone(): Query<Output, Connection> {
    const state = queryState(this);
    return createQuery<Output, Connection>({ ...state, handle: coreCall(() => state.handle.fork()) });
  }

  match<const Models extends readonly [object, ...object[]]>(
    ...bindings: { readonly [Index in keyof Models]: BoundVar<Models[Index]> }
  ): Query<Output, Connection> {
    const state = queryState(this);
    let handle = state.handle;
    const matched = [...state.matched];
    for (const binding of bindings) {
      const item = boundVarState(binding);
      requireSameProjection(
        state.projection,
        item.projection,
        "generated binding",
      );
      handle = coreCall(() => handle.addHidden(item.binding));
      matched.push(item.binding);
    }
    return createQuery<Output, Connection>({
      ...state,
      handle,
      matched: Object.freeze(matched),
    });
  }

  where(...predicates: readonly [Predicate, ...Predicate[]]): Query<Output, Connection> {
    const state = queryState(this);
    let handle = state.handle;
    for (const predicate of predicates) {
      const item = predicateState(predicate);
      requireSameProjection(
        state.projection,
        item.projection,
        "generated predicate",
      );
      handle = coreCall(() => handle.wherePredicate(item.handle));
    }
    return createQuery<Output, Connection>({ ...state, handle });
  }

  /**
   * Append ordering terms for `rows`, `first` and `pageBy`. Each order must
   * come from a field of a selected, non-collected binding.
   */
  sort<Selected>(
    this: Query<Selected, Connection>,
    ...orders: readonly [
      QueryOrder<SortOwners<Selected>>,
      ...QueryOrder<SortOwners<Selected>>[],
    ]
  ): Query<Selected, Connection> {
    const state = queryState(this);
    if (orders.length === 0) {
      throw new TypeError("Query.sort requires at least one generated order");
    }
    // A fork keeps the sorted query independently closable, as `where`
    // does, and refuses a closed parent.
    return createQuery<Selected, Connection>({
      ...state,
      handle: coreCall(() => state.handle.fork()),
      orders: Object.freeze([
        ...state.orders,
        ...nativeOrders(orders, state.projection),
      ]),
    });
  }

  allowCrossJoin<Left extends object, Right extends object>(
    left: BoundVar<Left>,
    right: BoundVar<Right>,
  ): Query<Output, Connection> {
    const state = queryState(this);
    const leftState = boundVarState(left);
    const rightState = boundVarState(right);
    requireSameProjection(
      state.projection,
      leftState.projection,
      "generated binding",
    );
    requireSameProjection(
      state.projection,
      rightState.projection,
      "generated binding",
    );
    return createQuery<Output, Connection>({
      ...state,
      handle: coreCall(() => state.handle.allowCrossJoin(
        leftState.binding,
        rightState.binding,
      )),
    });
  }

  /** The terminals of this query, explained instead of executed. */
  get explain(): QueryExplain<Output, Connection> {
    return new QueryExplain<Output, Connection>(this);
  }

  async one(): Promise<QueryResult<Connection, Output>> {
    const state = queryState(this);
    const result = await oneCall(state.executor, state);
    return decodeQueryResult<Connection, Output>(state, result, decodeOne);
  }

  async first(): Promise<QueryResult<Connection, Output | null>> {
    const state = queryState(this);
    const result = await firstCall(state.executor, state);
    return decodeQueryResult<Connection, Output | null>(state, result, decodeFirst);
  }

  async rows(options: RowsOptions): Promise<QueryResult<Connection, readonly Output[]>> {
    const state = queryState(this);
    const result = await rowsCall(state.executor, state, options);
    return decodeQueryResult<Connection, readonly Output[]>(state, result, decodeRows);
  }

  async pageBy<Root extends object>(
    root: BoundVar<Root>,
    options: PageOptions,
  ): Promise<QueryResult<Connection, Page<Output>>> {
    const state = queryState(this);
    const result = await pageCall(state.executor, state, root, options);
    return decodeQueryResult<Connection, Page<Output>>(state, result, decodePage);
  }

  /** Count distinct identities of the selected binding. */
  async count(
    this: RootQuery<Connection>,
  ): Promise<QueryResult<Connection, bigint>> {
    const state = queryState(this);
    const root = requireQueryRoot(state, "count");
    const result = await state.executor.count(state.handle, root);
    return decodeQueryResult<Connection, bigint>(state, result, decodeCount);
  }

  /** Whether any identity of the selected binding exists. */
  async exists(
    this: RootQuery<Connection>,
  ): Promise<QueryResult<Connection, boolean>> {
    const state = queryState(this);
    const root = requireQueryRoot(state, "exists");
    const result = await state.executor.exists(state.handle, root);
    return decodeQueryResult<Connection, boolean>(state, result, decodeExists);
  }

  async countBy<Root extends object>(root: BoundVar<Root>): Promise<QueryResult<Connection, bigint>> {
    const state = queryState(this);
    const result = await countByCall(state.executor, state, root);
    return decodeQueryResult<Connection, bigint>(state, result, decodeCount);
  }

  async existsBy<Root extends object>(root: BoundVar<Root>): Promise<QueryResult<Connection, boolean>> {
    const state = queryState(this);
    const result = await existsByCall(state.executor, state, root);
    return decodeQueryResult<Connection, boolean>(state, result, decodeExists);
  }

  /**
   * Reduce the selected binding's distinct stream to one typed tuple. A
   * `count` term must count that binding.
   */
  async reduce<
    const Terms extends readonly [Aggregate<unknown>, ...Aggregate<unknown>[]],
  >(
    this: RootQuery<Connection>,
    ...terms: Terms & AtMostSixteen<Terms>
  ): Promise<QueryResult<Connection, AggregateOutputs<Terms>>> {
    const state = queryState(this);
    const root = requireQueryRoot(state, "reduce");
    const prepared = prepareAggregateTerms(terms, state, root);
    const result = await reduceCall(state.executor, state, root, prepared);
    return decodeQueryResult<Connection, AggregateOutputs<Terms>>(state, result, (state, result) => materializeUngroupedReduction(state, result, prepared.outputs) as AggregateOutputs<Terms>);
  }

  /** Group the selected binding's stream by one binding before reducing. */
  groupBy<Group extends object>(
    this: RootQuery<Connection>,
    group: BoundVar<Group>,
  ): GroupedQuery<Group, Connection>;
  /** Group the selected binding's stream by one field's values. */
  groupBy<Group extends object>(
    this: RootQuery<Connection>,
    group: BoundField<Group>,
  ): GroupedQuery<Group, Connection>;
  /** Group the selected binding's stream by a tuple of field values. */
  groupBy<const Groups extends readonly [object, object, ...object[]]>(
    this: RootQuery<Connection>,
    ...groups: AtMostSixteen<{
      readonly [Index in keyof Groups]: BoundField<Groups[Index]>;
    }>
  ): GroupedQuery<Groups, Connection>;
  groupBy(
    this: RootQuery<Connection>,
    ...groups: readonly object[]
  ): GroupedQuery<object, Connection> {
    const state = queryState(this);
    const root = requireQueryRoot(state, "groupBy");
    const group = runtimeReductionGroup(groups, state.projection);
    // The core refuses too many group fields here, not at reduce().
    if (group.kind !== "binding") {
      const fields =
        group.kind === "field" ? [group.handle] : [...group.handles];
      coreCall(() => state.handle.checkGroupFields(fields));
    }
    return createGroupedQuery<object, Connection>(
      createQuery<unknown, Connection>({ ...state, handle: coreCall(() => state.handle.fork()) }),
      root,
      group,
    );
  }
}

/**
 * The terminals of one {@link Query}, explained instead of executed. Each
 * method takes its terminal's arguments and returns the program that
 * terminal would send on the query's connection, synchronously and
 * without provider I/O; a staged query is explained immediately.
 */
export class QueryExplain<out Output, Connection extends QueryConnection = DirectQueryConnection> {
  declare private readonly outputType: Output;
  declare private readonly connectionType: Connection;
  readonly #query: Query<Output, Connection>;

  /** @internal Use `query.explain`. */
  constructor(query: Query<Output, Connection>) {
    this.#query = query;
    Object.freeze(this);
  }

  #state(): QueryState {
    return queryState(this.#query);
  }

  #terminals(state: QueryState): RuntimeProjectionExplainer {
    return state.executor.explainer();
  }

  one(): ExecutionProgramExplanation {
    const state = this.#state();
    return oneCall(this.#terminals(state), state);
  }

  first(): ExecutionProgramExplanation {
    const state = this.#state();
    return firstCall(this.#terminals(state), state);
  }

  rows(options: RowsOptions): ExecutionProgramExplanation {
    const state = this.#state();
    return rowsCall(this.#terminals(state), state, options);
  }

  pageBy<Root extends object>(root: BoundVar<Root>, options: PageOptions): ExecutionProgramExplanation {
    const state = this.#state();
    return pageCall(this.#terminals(state), state, root, options);
  }

  count(this: QueryExplain<CompleteFacet<string>, Connection>): ExecutionProgramExplanation {
    const state = this.#state();
    return this.#terminals(state).count(state.handle, requireQueryRoot(state, "count"));
  }

  exists(this: QueryExplain<CompleteFacet<string>, Connection>): ExecutionProgramExplanation {
    const state = this.#state();
    return this.#terminals(state).exists(state.handle, requireQueryRoot(state, "exists"));
  }

  countBy<Root extends object>(root: BoundVar<Root>): ExecutionProgramExplanation {
    const state = this.#state();
    return countByCall(this.#terminals(state), state, root);
  }

  existsBy<Root extends object>(root: BoundVar<Root>): ExecutionProgramExplanation {
    const state = this.#state();
    return existsByCall(this.#terminals(state), state, root);
  }

  reduce<const Terms extends readonly [Aggregate<unknown>, ...Aggregate<unknown>[]]>(
    this: QueryExplain<CompleteFacet<string>, Connection>,
    ...terms: Terms & AtMostSixteen<Terms>
  ): ExecutionProgramExplanation {
    const state = this.#state();
    const root = requireQueryRoot(state, "reduce");
    const prepared = prepareAggregateTerms(terms, state, root);
    return reduceCall(this.#terminals(state), state, root, prepared);
  }
}

/** The terminal of one {@link GroupedQuery}, explained instead of executed. */
export class GroupedQueryExplain<out Group extends object, Connection extends QueryConnection = DirectQueryConnection> {
  declare private readonly groupType: Group;
  declare private readonly connectionType: Connection;
  readonly #grouped: GroupedQuery<Group, Connection>;

  /** @internal Use `grouped.explain`. */
  constructor(grouped: GroupedQuery<Group, Connection>) {
    this.#grouped = grouped;
    Object.freeze(this);
  }

  reduce<const Terms extends readonly [Aggregate<unknown>, ...Aggregate<unknown>[]]>(
    ...terms: Terms & AtMostSixteen<Terms>
  ): ExecutionProgramExplanation {
    const grouped = groupedQueryState(this.#grouped);
    const state = queryState(this.#grouped.__reductionQuery());
    const prepared = prepareAggregateTerms(terms, state, grouped.root);
    return groupedReduceCall(state.executor.explainer(), state, grouped, prepared);
  }
}

type RuntimeReductionGroup = (
  | Readonly<{ kind: "binding"; handle: RuntimeProjectionMatchBinding }>
  | Readonly<{
      kind: "field";
      handle: RuntimeProjectionMatchField;
      attributeTypeKey: string;
    }>
  | Readonly<{
      kind: "fields";
      handles: readonly RuntimeProjectionMatchField[];
      attributeTypeKeys: readonly string[];
    }>
) &
  Readonly<{
    /** The bindings the group keys come from, attached at reduce if needed. */
    bindings: readonly RuntimeProjectionMatchBinding[];
  }>;

function runtimeReductionGroup(
  groups: readonly object[],
  projection: InstalledRuntimeProjection,
): RuntimeReductionGroup {
  if (groups.length === 0) {
    throw new TypeError(
      "generated aggregate grouping requires at least one group",
    );
  }
  const binding =
    groups.length === 1 ? boundVarStates.get(groups[0]!) : undefined;
  if (binding !== undefined) {
    requireSameProjection(
      projection,
      binding.projection,
      "generated aggregate group",
    );
    return Object.freeze({
      kind: "binding",
      handle: binding.binding,
      bindings: Object.freeze([binding.binding]),
    });
  }
  const fields = groups.map((group) => {
    const field = boundFieldQueryStates.get(group);
    if (field === undefined) {
      throw new TypeError(
        "generated aggregate grouping requires one BoundVar or one or more BoundFields",
      );
    }
    requireSameProjection(
      projection,
      field.projection,
      "generated aggregate group field",
    );
    return field;
  });
  if (fields.length === 1) {
    return Object.freeze({
      kind: "field",
      handle: fields[0]!.handle,
      attributeTypeKey: fields[0]!.attributeTypeKey,
      bindings: Object.freeze([fields[0]!.binding]),
    });
  }
  return Object.freeze({
    kind: "fields",
    handles: Object.freeze(fields.map((field) => field.handle)),
    attributeTypeKeys: Object.freeze(
      fields.map((field) => field.attributeTypeKey),
    ),
    bindings: Object.freeze(fields.map((field) => field.binding)),
  });
}

interface GroupedQueryState {
  readonly query: Query<unknown, QueryConnection>;
  readonly root: RuntimeProjectionMatchBinding;
  readonly group: RuntimeReductionGroup;
}
const groupedQueryStates = new WeakMap<object, GroupedQueryState>();

/** Immutable generated grouped-reduction query. */
export class GroupedQuery<out Group extends object, Connection extends QueryConnection = DirectQueryConnection> {
  private constructor(state: GroupedQueryState) {
    groupedQueryStates.set(this, Object.freeze(state));
    Object.freeze(this);
  }

  close(): void {
    groupedQueryState(this).query.close();
  }
  get isClosed(): boolean {
    return groupedQueryState(this).query.isClosed;
  }

  match<const Models extends readonly [object, ...object[]]>(
    ...bindings: { readonly [Index in keyof Models]: BoundVar<Models[Index]> }
  ): GroupedQuery<Group, Connection> {
    const state = groupedQueryState(this);
    let query = state.query;
    for (const binding of bindings) {
      query = query.match(binding);
    }
    return createGroupedQuery<Group, Connection>(query, state.root, state.group);
  }

  where(
    ...predicates: readonly [Predicate, ...Predicate[]]
  ): GroupedQuery<Group, Connection> {
    const state = groupedQueryState(this);
    return createGroupedQuery<Group, Connection>(
      state.query.where(...predicates),
      state.root,
      state.group,
    );
  }

  allowCrossJoin<Left extends object, Right extends object>(
    left: BoundVar<Left>,
    right: BoundVar<Right>,
  ): GroupedQuery<Group, Connection> {
    const state = groupedQueryState(this);
    return createGroupedQuery<Group, Connection>(
      state.query.allowCrossJoin(left, right),
      state.root,
      state.group,
    );
  }

  /**
   * @internal The query the reduction runs on: each group binding that is
   * neither the root nor matched is matched after the explicit matches, as
   * Rust does, so the plan equals a trailing `.match(groupBinding)`.
   */
  __reductionQuery(): Query<unknown, QueryConnection> {
    const grouped = groupedQueryState(this);
    const state = queryState(grouped.query);
    let handle = state.handle;
    const matched = [...state.matched];
    for (const binding of grouped.group.bindings) {
      if (binding === grouped.root || matched.includes(binding)) continue;
      handle = coreCall(() => handle.addHidden(binding));
      matched.push(binding);
    }
    return handle === state.handle
      ? grouped.query
      : createQuery<unknown, QueryConnection>({
          ...state,
          handle,
          matched: Object.freeze(matched),
        });
  }

  /** @internal The canonical unvalidated request of a `count` reduction. */
  __reductionDiagnostic(): string {
    const grouped = groupedQueryState(this);
    const handle = queryState(this.__reductionQuery()).handle;
    const group = grouped.group;
    return coreCall(() =>
      group.kind === "binding"
        ? handle.reduceByDiagnostic(grouped.root, group.handle, ["count"], [null])
        : group.kind === "field"
          ? handle.reduceByFieldDiagnostic(grouped.root, group.handle, ["count"], [null])
          : handle.reduceByFieldsDiagnostic(grouped.root, [...group.handles], ["count"], [null]),
    );
  }

  /** The terminal of this grouped query, explained instead of executed. */
  get explain(): GroupedQueryExplain<Group, Connection> {
    return new GroupedQueryExplain<Group, Connection>(this);
  }

  /** Reduce each group to one typed tuple; a `count` must count the root. */
  async reduce<
    const Terms extends readonly [Aggregate<unknown>, ...Aggregate<unknown>[]],
  >(
    ...terms: Terms & AtMostSixteen<Terms>
  ): Promise<QueryResult<Connection, readonly (readonly [Group, AggregateOutputs<Terms>])[]>> {
    const grouped = groupedQueryState(this);
    const state = queryState(this.__reductionQuery());
    const prepared = prepareAggregateTerms(terms, state, grouped.root);
    const result = await groupedReduceCall(state.executor, state, grouped, prepared);
    return decodeQueryResult<Connection, readonly (readonly [Group, AggregateOutputs<Terms>])[]>(state, result, (state, result) => materializeGroupedReduction(state, result, grouped.group, prepared.outputs) as readonly (readonly [Group, AggregateOutputs<Terms>])[]);
  }
}

/**
 * A proxy connection whose transport the host performs.
 *
 * `exchange` sends one request to the server's query route and resolves to
 * its reply; the host owns routing and authentication, and no retry is
 * performed. `advertisement` is the server's capability advertisement.
 * `answerLimits`, when given, is the ceiling every session on this
 * connection runs under; left out, the proxy (wire) defaults are.
 */
export class ExchangeConnection {
  readonly #advertisement: Uint8Array;
  readonly #exchange: RuntimeProjectionRemoteExchange;
  readonly #answerLimits: QueryExecutionResourceLimits | undefined;

  constructor(
    advertisement: Uint8Array,
    exchange: RuntimeProjectionRemoteExchange,
    options: Readonly<{ answerLimits?: QueryExecutionResourceLimits }> = {},
  ) {
    if (!(advertisement instanceof Uint8Array)) {
      throw new TypeError(
        "generated remote advertisement must be a Uint8Array",
      );
    }
    if (typeof exchange !== "function") {
      throw new TypeError("generated remote exchange must be callable");
    }
    const answerLimits = options.answerLimits;
    if (
      answerLimits !== undefined &&
      !(answerLimits instanceof QueryExecutionResourceLimits)
    ) {
      throw new TypeError(
        "generated answer limits must be QueryExecutionResourceLimits",
      );
    }
    // Snapshot so later caller writes cannot change the verified bytes.
    this.#advertisement = advertisement.slice();
    this.#exchange = exchange;
    this.#answerLimits = answerLimits;
    Object.freeze(this);
  }

  /** A copy of the server's capability advertisement. */
  get advertisement(): Uint8Array {
    return this.#advertisement.slice();
  }
  get exchange(): RuntimeProjectionRemoteExchange {
    return this.#exchange;
  }
  get answerLimits(): QueryExecutionResourceLimits | undefined {
    return this.#answerLimits;
  }
}

/** Every connection a {@link QuerySession} runs on. */
export type DirectQueryConnection =
  | RuntimeProjectionConnection
  | ProxyConnection
  | ExchangeConnection;

export type QueryConnection = DirectQueryConnection | StagedTransaction;
type QueryResult<Connection, Output> = Connection extends StagedTransaction ? Pending<Output> : Output;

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

/** Bind one connection to the session's executor. The only connection-kind branch. */
function queryExecutor(
  projection: InstalledRuntimeProjection,
  connection: QueryConnection,
  resources: QueryExecutionResourceLimits,
  cancellation: QueryCancellation,
): RuntimeProjectionRemote<RuntimeProjectionQueryResult> {
  if (connection instanceof StagedTransaction) {
    return projection.staged(connection);
  }
  if (connection instanceof ExchangeConnection) {
    return projection.remote(
      requireQueryAuthority(),
      connection.advertisement,
      connection.exchange,
      resources,
      cancellation,
      connection.answerLimits,
    );
  }
  if (typeof connection !== "object" || connection === null) {
    throw new TypeError(
      "generated QuerySession requires a Database, TransactionContext, ProxyConnection, or ExchangeConnection",
    );
  }
  return projection.direct(connection);
}

/**
 * Author and run queries over one connection.
 *
 * The connection is a direct `Database` or transaction, a
 * `ProxyConnection` from `connectProxy`, or an `ExchangeConnection`. The
 * session, its queries, and their results are the same on every kind;
 * terminals return promises on all of them.
 */
export function query<Connection extends QueryConnection>(
  connection: Connection,
  options?: ConstructorParameters<typeof QuerySession>[1],
): QuerySession<Connection> {
  return new QuerySession(connection, options);
}

export class QuerySession<Connection extends QueryConnection = DirectQueryConnection> {
  readonly #executor: RuntimeProjectionRemote<RuntimeProjectionQueryResult>;
  readonly #projection: InstalledRuntimeProjection;
  readonly #session: RuntimeProjectionMatchSession;

  constructor(
    connection: Connection,
    options: Readonly<{
      resources?: QueryExecutionResourceLimits;
      cancellation?: QueryCancellation;
      queryLimits?: QueryLimits;
    }> = {},
  ) {
    const resources = options.resources ?? new QueryExecutionResourceLimits();
    const cancellation = options.cancellation ?? new QueryCancellation();
    if (!(resources instanceof QueryExecutionResourceLimits)) {
      throw new TypeError(
        "generated query resources must be QueryExecutionResourceLimits",
      );
    }
    if (!(cancellation instanceof QueryCancellation)) {
      throw new TypeError(
        "generated query cancellation must be QueryCancellation",
      );
    }
    if (
      options.queryLimits !== undefined &&
      !(options.queryLimits instanceof QueryLimits)
    ) {
      throw new TypeError("generated query limits must be QueryLimits");
    }
    this.#projection = requireProjection();
    this.#executor = queryExecutor(
      this.#projection,
      connection,
      resources,
      cancellation,
    );
    this.#session = this.#projection.matchSession(
      resources,
      cancellation,
      options.queryLimits,
    );
    Object.freeze(this);
  }

  /** Close this authoring session and invalidate every descendant query terminal. */
  close(): void {
    coreCall(() => this.#session.close());
  }
  get isClosed(): boolean {
    return this.#session.isClosed;
  }

  var<Id extends string, Model extends object, Tokens extends object>(
    model: QueryModelToken<Id, Model, false, Tokens>,
    matchMode?: "exact",
  ): BoundVar<Model, "exact"> & BoundMembers<Tokens, Model>;
  var<Id extends string, Model extends object, Tokens extends object>(
    model: QueryModelToken<Id, Model, boolean, Tokens>,
    matchMode: "subtypes",
  ): BoundVar<Model, "subtypes"> & BoundMembers<Tokens, Model>;
  var<Id extends string, Model extends object, Tokens extends object>(
    model: QueryModelToken<Id, Model, boolean, Tokens>,
    matchMode: QueryMatchMode = "exact",
  ): (BoundVar<Model, "exact"> | BoundVar<Model, "subtypes">) & BoundMembers<Tokens, Model> {
    const entry = exactModelToken(model);
    const label = this.#projection.matchModelType(entry.token.typeKey);
    // The core parses the mode; an unknown spelling is `unknown_enum_value`.
    const binding = coreCall(() => this.#session.binding(label, matchMode));
    const state: BoundVarState = {
      binding,
      handle: coreCall(() => binding.one()),
      projection: this.#projection,
      modelTypeKey: entry.token.typeKey,
      collection: false,
      matchMode,
    };
    const bound = matchMode === "exact"
      ? new BoundVarValue<Model, "exact">(state, entry.definition)
      : new BoundVarValue<Model, "subtypes">(state, entry.definition);
    return bound as typeof bound & BoundMembers<Tokens, Model>;
  }

  exact<Id extends string, Model extends object, Tokens extends object>(
    model: QueryModelToken<Id, Model, false, Tokens>,
  ): BoundVar<Model, "exact"> & BoundMembers<Tokens, Model> {
    return this.var(model, "exact");
  }

  subtypes<Id extends string, Model extends object, Tokens extends object>(
    model: QueryModelToken<Id, Model, boolean, Tokens>,
  ): BoundVar<Model, "subtypes"> & BoundMembers<Tokens, Model> {
    return this.var(model, "subtypes");
  }

  /** @internal Construct one nominal projected scalar function input. */
  __functionInput<Value extends { readonly value: unknown }>(
    value: Value,
  ): FunctionInput<Value["value"]> {
    const wire = lowerProjectedValue(value);
    if (wire.form !== "complete" || wire.value === null) {
      throw new TypeError(
        "schema-function inputs require projected attribute values",
      );
    }
    const json = JSON.stringify({
      value_type: wire.value.valueType,
      value: wire.value.value,
    });
    return createFunctionInput({
      handle: coreCall(() => this.#session.functionValueJson(wire.typeKey, json)),
      projection: this.#projection,
    });
  }

  /** @internal Invoke one exact nominal generated scalar schema function. */
  __callFunction<
    Id extends string,
    Arguments extends readonly unknown[],
    Domain,
  >(
    token: FunctionToken<Id, Arguments, Domain>,
    arguments_: readonly unknown[],
  ): FunctionCall<Domain> {
    const tokenState = functionTokenStates.get(token);
    if (tokenState === undefined) {
      throw new TypeError(
        "generated schema-function token is not installed by this package",
      );
    }
    const argumentsNative: RuntimeProjectionMatchFunctionArgument[] =
      arguments_.map((argument) => {
        const binding = boundVarStates.get(argument as object);
        if (binding !== undefined) {
          requireSameProjection(
            this.#projection,
            binding.projection,
            "schema function binding",
          );
          return coreCall(() => binding.binding.functionArgument());
        }
        const input = functionInputStates.get(argument as object);
        if (input !== undefined) {
          requireSameProjection(
            this.#projection,
            input.projection,
            "schema function input",
          );
          return coreCall(() => input.handle.functionArgument());
        }
        const call = functionCallStates.get(argument as object);
        if (call !== undefined) {
          requireSameProjection(
            this.#projection,
            call.projection,
            "schema function call",
          );
          return coreCall(() => call.handle.functionArgument());
        }
        throw new TypeError("invalid generated schema-function argument");
      });
    const handle = this.#session
      .functionById(tokenState.id)
      .call(argumentsNative);
    return createFunctionCall(handle, this.#projection);
  }

  reachable<
    Source extends object,
    SourceMode extends QueryMatchMode,
    Target extends object,
    TargetMode extends QueryMatchMode,
    RelationId extends string,
    Relation extends object,
    FromOwner extends string,
    FromRole extends string,
    FromPlayer extends object,
    FromSubtypeRoot extends object,
    ToOwner extends string,
    ToRole extends string,
    ToPlayer extends object,
    ToSubtypeRoot extends object,
  >(
    source: BoundVar<Source, SourceMode> &
      RoleBindingCompatibility<Source, SourceMode, FromPlayer, FromSubtypeRoot>,
    target: BoundVar<Target, TargetMode> &
      RoleBindingCompatibility<Target, TargetMode, ToPlayer, ToSubtypeRoot>,
    relation: QueryModelToken<RelationId, Relation>,
    roleFrom: RoleToken<FromOwner, FromRole, FromPlayer, FromSubtypeRoot> &
      (RelationId extends FromOwner ? object : never),
    roleTo: RoleToken<ToOwner, ToRole, ToPlayer, ToSubtypeRoot> &
      (RelationId extends ToOwner ? object : never),
    bounds: Readonly<{ minDepth: number; maxDepth: number }>,
  ): Predicate {
    const sourceState = boundVarState(source);
    const targetState = boundVarState(target);
    requireSameProjection(
      this.#projection,
      sourceState.projection,
      "generated reachable source",
    );
    requireSameProjection(
      this.#projection,
      targetState.projection,
      "generated reachable target",
    );
    const relationEntry = exactModelToken(relation);
    const from = exactRoleToken(
      roleFrom,
      relationEntry.token.typeKey,
      sourceState,
      "roleFrom",
    );
    const to = exactRoleToken(
      roleTo,
      relationEntry.token.typeKey,
      targetState,
      "roleTo",
    );
    return new PredicateValue(
      coreCall(() =>
        this.#session.reachable(
          this.#projection.matchModelType(relationEntry.token.typeKey),
          roleIdentityLabel(from.role),
          roleIdentityLabel(to.role),
          sourceState.binding,
          targetState.binding,
          bounds.minDepth,
          bounds.maxDepth,
        ),
      ),
      this.#projection,
    );
  }

  select<
    const Selections extends readonly [
      Selection<unknown>,
      ...Selection<unknown>[],
    ],
  >(
    ...selections: Selections & AtMostSixteen<Selections>
  ): Query<PositionalOutput<Selections>, Connection> {
    const states = querySelections(selections, this.#projection);
    const shape = coreCall(() =>
      this.#session.positional(states.map((state) => state.handle)),
    );
    const only = selections.length === 1 ? boundVarStates.get(selections[0]!) : undefined;
    return createQuery<PositionalOutput<Selections>, Connection>({
      handle: coreCall(() => this.#session.query(shape)),
      projection: this.#projection,
      executor: this.#executor,
      orders: Object.freeze([]),
      root: only === undefined ? null : only.binding,
      matched: Object.freeze([]),
    });
  }


  queryNamed<const Shape extends Readonly<Record<string, Selection<unknown>>>>(
    selections: NamedSelectionInput<Shape>,
  ): Query<NamedOutput<Shape>, Connection> {
    const entries = Object.entries(selections) as [
      string,
      Selection<unknown>,
    ][];
    const states = querySelections(
      entries.map(([, selection]) => selection),
      this.#projection,
    );
    const shape = coreCall(() =>
      this.#session.named(
        entries.map(([name]) => name),
        states.map((state) => state.handle),
      ),
    );
    return createQuery<NamedOutput<Shape>, Connection>({
      handle: coreCall(() => this.#session.query(shape)),
      projection: this.#projection,
      executor: this.#executor,
      orders: Object.freeze([]),
      root: null,
      matched: Object.freeze([]),
    });
  }
}

/** Run a native composition call; a core refusal surfaces as `TypeBridgeError`. */
function coreCall<Result>(operation: () => Result): Result {
  return projectedManagerNativeCall(operation);
}

function decodeQueryResult<Connection, Output>(
  state: QueryState,
  result: RuntimeProjectionQueryResult,
  decode: (state: QueryState, result: RuntimeProjectionMatchResult) => Output,
): QueryResult<Connection, Output> {
  const value = "getQueryResult" in result
    ? new Pending<Output>(result, (_json, _projection, typed) => {
        if (typed === undefined) throw tableError("internal_failure", "typed query pending has no validated proof");
        return decode(state, typed);
      }, true)
    : decode(state, result);
  return value as QueryResult<Connection, Output>;
}

function decodeOne<Output>(state: QueryState, result: RuntimeProjectionMatchResult): Output {
  return materializeRows(state, result)[0] as Output;
}
function decodeFirst<Output>(state: QueryState, result: RuntimeProjectionMatchResult): Output | null {
  return (materializeRows(state, result)[0] as Output | undefined) ?? null;
}
function decodeRows<Output>(state: QueryState, result: RuntimeProjectionMatchResult): readonly Output[] {
  return Object.freeze(materializeRows(state, result)) as readonly Output[];
}
function decodePage<Output>(state: QueryState, result: RuntimeProjectionMatchResult): Page<Output> {
  return Object.freeze({ items: Object.freeze(materializePageRows(state, result)) as readonly Output[], offset: result.pageOffset(state.handle), limit: result.pageLimit(state.handle), total: result.pageTotal(state.handle) });
}
function decodeCount(state: QueryState, result: RuntimeProjectionMatchResult): bigint { return result.countValue(state.handle); }
function decodeExists(state: QueryState, result: RuntimeProjectionMatchResult): boolean { return result.existsValue(state.handle); }

function createQuery<Output, Connection extends QueryConnection = DirectQueryConnection>(state: QueryState): Query<Output, Connection> {
  const Constructor = Query as unknown as new (
    state: QueryState,
  ) => Query<Output, Connection>;
  return new Constructor(state);
}

function queryState(query: object): QueryState {
  return queryStateUnchecked(query);
}

function queryStateUnchecked(query: object): QueryState {
  const state = queryStates.get(query);
  if (state === undefined)
    throw new TypeError("generated Query has invalid lineage");
  return state;
}

function createGroupedQuery<Group extends object, Connection extends QueryConnection = DirectQueryConnection>(
  query: Query<unknown, QueryConnection>,
  root: RuntimeProjectionMatchBinding,
  group: RuntimeReductionGroup,
): GroupedQuery<Group, Connection> {
  const Constructor = GroupedQuery as unknown as new (
    state: GroupedQueryState,
  ) => GroupedQuery<Group, Connection>;
  return new Constructor({ query, root, group });
}

function groupedQueryState(query: object): GroupedQueryState {
  const state = groupedQueryStates.get(query);
  if (state === undefined)
    throw new TypeError("generated GroupedQuery has invalid lineage");
  return state;
}

interface PreparedAggregateTerms {
  readonly reducers: RuntimeProjectionReduction[];
  readonly inputs: (RuntimeProjectionMatchField | null)[];
  readonly outputs: readonly ReductionOutputSpec[];
}

function prepareAggregateTerms(
  terms: readonly Aggregate<unknown>[],
  query: QueryState,
  root: RuntimeProjectionMatchBinding,
): PreparedAggregateTerms {
  const projection = query.projection;
  const counted: RuntimeProjectionMatchBinding[] = [];
  const reducers: RuntimeProjectionReduction[] = [];
  const inputs: (RuntimeProjectionMatchField | null)[] = [];
  const outputs: ReductionOutputSpec[] = [];
  for (const term of terms) {
    const state = aggregateQueryStates.get(term as object);
    if (state === undefined) {
      throw new TypeError("generated aggregate term has invalid lineage");
    }
    if (state.projection !== null) {
      requireSameProjection(
        projection,
        state.projection,
        "generated aggregate field",
      );
    }
    if (state.binding !== null) counted.push(state.binding);
    reducers.push(state.reducer);
    inputs.push(state.input);
    outputs.push(state.output);
  }
  // The core counts the root stream; it refuses a count of another binding
  // (`reduce_count_binding_mismatch`) before any I/O.
  if (counted.length > 0) coreCall(() => query.handle.checkCountRoots(root, counted));
  return { reducers, inputs, outputs: Object.freeze(outputs) };
}

function selectionState(selection: object): SelectionState {
  const state = selectionStates.get(selection);
  if (state === undefined)
    throw new TypeError("generated selection has invalid lineage");
  return state;
}

function boundVarState(binding: object): BoundVarState {
  const state = boundVarStates.get(binding);
  if (state === undefined)
    throw new TypeError("generated binding has invalid lineage");
  return state;
}

function setsDisjoint(
  left: ReadonlySet<string>,
  right: ReadonlySet<string>,
): boolean {
  for (const value of left) {
    if (right.has(value)) return false;
  }
  return true;
}

function typeIdentityKey(value: unknown, context: string): string {
  assertRecord(value, context);
  const kind = value["kind"];
  const label = value["label"];
  if (typeof kind !== "string" || typeof label !== "string") {
    throw new TypeError(`${context} has no model kind and label`);
  }
  return JSON.stringify({ kind, label });
}

function nominalUpcastTypeKeys(entry: RuntimeModelEntry): ReadonlySet<string> {
  const metadata = entry.definition.metadata;
  assertRecord(metadata, "generated model metadata");
  const completeRead = metadata["complete_read"];
  assertRecord(completeRead, "generated complete-read metadata");
  const upcasts = completeRead["nominal_upcasts"];
  if (!Array.isArray(upcasts)) {
    throw new TypeError(
      "generated complete-read metadata has no nominal upcasts",
    );
  }
  return new Set(
    upcasts.map((identity) =>
      typeIdentityKey(identity, "generated nominal upcast"),
    ),
  );
}

function modelDomainTypeKeys(state: BoundVarState): ReadonlySet<string> {
  const entry = runtimeModels.get(state.modelTypeKey);
  if (entry === undefined) throw new TypeError("generated binding has no model");
  const metadata = entry.definition.metadata;
  assertRecord(metadata, "generated model metadata");
  const declaration = metadata["declaration"];
  assertRecord(declaration, "generated model declaration");
  if (state.matchMode === "exact" && declaration["is_abstract"] !== true) {
    return new Set([state.modelTypeKey]);
  }
  const domain = new Set<string>();
  for (const [typeKey, entry] of runtimeModels) {
    if (
      typeKey === state.modelTypeKey ||
      nominalUpcastTypeKeys(entry).has(state.modelTypeKey)
    ) {
      domain.add(typeKey);
    }
  }
  return domain;
}

function boundFieldState(field: object): BoundFieldState {
  const state = boundFieldQueryStates.get(field);
  if (state === undefined)
    throw new TypeError("generated field has invalid lineage");
  return state;
}

function boundRoleState(role: object): BoundRoleState {
  const state = boundRoleQueryStates.get(role);
  if (state === undefined)
    throw new TypeError("generated role has invalid lineage");
  return state;
}

function predicateState(predicate: object): Readonly<{
  handle: RuntimeProjectionMatchPredicate;
  projection: InstalledRuntimeProjection;
}> {
  const state = predicateQueryStates.get(predicate);
  if (state === undefined)
    throw new TypeError("generated predicate has invalid lineage");
  return state;
}

function orderState(order: object): Readonly<{
  handle: RuntimeProjectionMatchOrder;
  projection: InstalledRuntimeProjection;
}> {
  const state = orderQueryStates.get(order);
  if (state === undefined)
    throw new TypeError("generated order has invalid lineage");
  return state;
}

function tokenForTypeKey(typeKey: string): RuntimeModelToken {
  const entry = runtimeModels.get(typeKey);
  if (entry === undefined)
    throw new TypeError("generated token identifies an unknown package model");
  return entry.token;
}

function attributeModelTypeKey(identity: string): string {
  if (runtimeModels.has(identity)) return identity;
  try {
    const label = JSON.parse(identity) as unknown;
    if (typeof label === "string") {
      const typeKey = JSON.stringify({ kind: "attribute", label });
      tokenForTypeKey(typeKey);
      return typeKey;
    }
  } catch {
    // Fall through to the exact package-model rejection below.
  }
  throw new TypeError(
    "generated field token identifies an unknown package attribute model",
  );
}

function roleIdentityLabel(identity: string): string {
  try {
    const parsed = JSON.parse(identity) as unknown;
    assertRecord(parsed, "generated role identity");
    if (typeof parsed["label"] === "string") return parsed["label"];
  } catch {
    // Some providers encode a role identity directly as its label.
  }
  return identity;
}

function exactRoleToken(
  token: object,
  owner: string,
  player: BoundVarState,
  context: string,
): RoleTokenDefinition<string, string> {
  const definition = roleTokenStates.get(token);
  if (definition === undefined || definition.owner !== owner) {
    throw new TypeError(
      `generated ${context} token has the wrong relation owner`,
    );
  }
  if (
    setsDisjoint(
      new Set(definition.acceptedPlayers),
      modelDomainTypeKeys(player),
    )
  ) {
    throw new TypeError(
      `generated ${context} token does not accept its endpoint`,
    );
  }
  return definition;
}

function querySelections(
  selections: readonly Selection<unknown>[],
  projection: InstalledRuntimeProjection,
): readonly SelectionState[] {
  if (selections.length === 0)
    throw new TypeError("generated query requires at least one selection");
  return selections.map((selection) => {
    const state = selectionState(selection);
    requireSameProjection(projection, state.projection, "generated selection");
    return state;
  });
}

function nativeOrders(
  orders: readonly QueryOrder<unknown>[],
  projection: InstalledRuntimeProjection,
): RuntimeProjectionMatchOrder[] {
  return orders.map((order) => {
    const state = orderState(order);
    requireSameProjection(projection, state.projection, "generated order");
    return state.handle;
  });
}

function materializeThing(
  state: QueryState,
  thing: RuntimeProjectionMatchThing,
): unknown {
  return hydrateOrderedProjectedEnvelope(
    state.projection.materializeMatchThingProjected(thing),
  );
}

let retainDecodedSnapshot = <Complete>(
  _projection: InstalledRuntimeProjection,
  value: Complete,
): Complete => value;

function materializeUngroupedReduction(
  state: QueryState,
  result: RuntimeProjectionMatchResult,
  outputs: readonly ReductionOutputSpec[],
): readonly unknown[] {
  if (result.reductionRowCount(state.handle) !== 1) {
    throw new TypeError(
      "generated ungrouped aggregate did not return exactly one row",
    );
  }
  return materializeReductionValues(state, result, 0, outputs);
}

function materializeGroupedReduction(
  state: QueryState,
  result: RuntimeProjectionMatchResult,
  group: RuntimeReductionGroup,
  outputs: readonly ReductionOutputSpec[],
): readonly (readonly [unknown, readonly unknown[]])[] {
  return Object.freeze(
    Array.from(
      { length: result.reductionRowCount(state.handle) },
      (_, rowIndex) =>
        Object.freeze([
          group.kind === "binding"
            ? materializeThing(
                state,
                result.reductionGroup(state.handle, rowIndex),
              )
            : group.kind === "field"
              ? materializeFieldGroup(
                  state,
                  result,
                  rowIndex,
                  group.attributeTypeKey,
                )
              : materializeFieldGroups(
                  state,
                  result,
                  rowIndex,
                  group.attributeTypeKeys,
                ),
          materializeReductionValues(state, result, rowIndex, outputs),
        ] as const),
    ),
  );
}

function materializeFieldGroup(
  state: QueryState,
  result: RuntimeProjectionMatchResult,
  rowIndex: number,
  attributeTypeKey: string,
): unknown {
  const parsed = JSON.parse(
    result.reductionGroupValueJson(state.handle, rowIndex),
  ) as unknown;
  assertRecord(parsed, "native field group value");
  const valueType = parsed["valueType"];
  const value = parsed["value"];
  if (!isScalarValueType(valueType) || !isScalarWireValue(value)) {
    throw new TypeError("native field group value has an invalid scalar wire");
  }
  const entry = runtimeModels.get(attributeTypeKey);
  if (entry === undefined || entry.definition.valueType !== valueType) {
    throw new TypeError(
      "native field group value differs from its generated attribute type",
    );
  }
  return entry.token[HYDRATE_COMPLETE_BRAND](
    null,
    attributeInputFromWire({ valueType, value }),
  );
}

function materializeFieldGroups(
  state: QueryState,
  result: RuntimeProjectionMatchResult,
  rowIndex: number,
  attributeTypeKeys: readonly string[],
): readonly unknown[] {
  const parsed = JSON.parse(
    result.reductionGroupValuesJson(state.handle, rowIndex),
  ) as unknown;
  if (!Array.isArray(parsed) || parsed.length !== attributeTypeKeys.length) {
    throw new TypeError("native tuple field group has an invalid arity");
  }
  return Object.freeze(
    parsed.map((value, index) => {
      assertRecord(value, "native tuple field group value");
      const valueType = value["valueType"];
      const scalar = value["value"];
      if (!isScalarValueType(valueType) || !isScalarWireValue(scalar)) {
        throw new TypeError(
          "native tuple field group value has an invalid scalar wire",
        );
      }
      const entry = runtimeModels.get(attributeTypeKeys[index]!);
      if (entry === undefined || entry.definition.valueType !== valueType) {
        throw new TypeError(
          "native tuple field group value differs from its generated attribute type",
        );
      }
      return entry.token[HYDRATE_COMPLETE_BRAND](
        null,
        attributeInputFromWire({ valueType, value: scalar }),
      );
    }),
  );
}

function materializeReductionValues(
  state: QueryState,
  result: RuntimeProjectionMatchResult,
  rowIndex: number,
  outputs: readonly ReductionOutputSpec[],
): readonly unknown[] {
  if (result.reductionValueCount(state.handle, rowIndex) !== outputs.length) {
    throw new TypeError(
      "generated aggregate result term count changed after validation",
    );
  }
  return Object.freeze(
    outputs.map((output, valueIndex) => {
      const kind = result.reductionValueKind(
        state.handle,
        rowIndex,
        valueIndex,
      );
      if (kind !== output.kind) {
        throw new TypeError(
          "generated aggregate result kind changed after validation",
        );
      }
      const value =
        output.kind === "count"
          ? result.reductionCountValue(state.handle, rowIndex, valueIndex)
          : output.kind === "long"
            ? result.reductionLongValue(state.handle, rowIndex, valueIndex)
            : result.reductionDoubleValue(state.handle, rowIndex, valueIndex);
      if (!output.optional && value === null) {
        throw new TypeError(
          "generated aggregate returned a missing required value",
        );
      }
      return value;
    }),
  );
}

function materializeRows(
  state: QueryState,
  result: RuntimeProjectionMatchResult,
): unknown[] {
  const outputCount = result.outputSlotCount(state.handle);
  const names = result.outputNames(state.handle);
  const rows: unknown[] = [];
  for (
    let rowIndex = 0;
    rowIndex < result.rowCount(state.handle);
    rowIndex += 1
  ) {
    if (result.slotCount(state.handle, rowIndex) !== outputCount) {
      throw new TypeError(
        "generated query result slot count changed after validation",
      );
    }
    const slots = Array.from({ length: outputCount }, (_, slotIndex) =>
      materializeThing(
        state,
        result.slotThing(state.handle, rowIndex, slotIndex),
      ),
    );
    rows.push(materializeOutput(slots, names));
  }
  return rows;
}

function materializePageRows(
  state: QueryState,
  result: RuntimeProjectionMatchResult,
): unknown[] {
  const outputCount = result.outputSlotCount(state.handle);
  const names = result.outputNames(state.handle);
  const rows: unknown[] = [];
  for (
    let entryIndex = 0;
    entryIndex < result.pageEntryCount(state.handle);
    entryIndex += 1
  ) {
    if (result.pageSlotCount(state.handle, entryIndex) !== outputCount) {
      throw new TypeError(
        "generated page result slot count changed after validation",
      );
    }
    const slots: unknown[] = [];
    for (let slotIndex = 0; slotIndex < outputCount; slotIndex += 1) {
      const values = Array.from(
        {
          length: result.pageSlotValueCount(
            state.handle,
            entryIndex,
            slotIndex,
          ),
        },
        (_, valueIndex) =>
          materializeThing(
            state,
            result.pageSlotThing(
              state.handle,
              entryIndex,
              slotIndex,
              valueIndex,
            ),
          ),
      );
      slots.push(
        result.outputSlotIsCollection(state.handle, slotIndex)
          ? Object.freeze(values)
          : values[0],
      );
    }
    rows.push(materializeOutput(slots, names));
  }
  return rows;
}

function materializeOutput(
  slots: readonly unknown[],
  names: readonly string[] | null,
): unknown {
  if (names !== null) {
    return Object.freeze(
      Object.fromEntries(names.map((name, index) => [name, slots[index]])),
    );
  }
  return slots.length === 1 ? slots[0] : Object.freeze(slots);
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

export function defineFunctionToken<
  Id extends string,
  Arguments extends readonly unknown[],
  Result,
>(definition: {
  readonly id: Id;
  readonly name: string;
  readonly metadata: unknown;
}): FunctionToken<Id, Arguments, Result> {
  const token = Object.freeze({
    kind: "function",
    name: definition.name,
    metadata: definition.metadata,
  });
  functionTokenStates.set(token, { id: definition.id });
  return token as FunctionToken<Id, Arguments, Result>;
}


/** Canonical collection semantics shared by every generated package. */
export interface Multiplicity {
  readonly collection_mode?: "ordered_list";
}

const TYPE_BRIDGE_ORDERED_COLLECTION_RESOURCE_VERSION = 4 as const;

/** One exact IID plus its immutable complete replacement. */
export type ProjectedBatchUpdate<Complete> = readonly [
  iid: Iid,
  replacement: Complete,
];

/** Closed comparison vocabulary for canonical generated-manager filters. */
export type ProjectedManagerComparison =
  | "eq"
  | "ne"
  | "lt"
  | "le"
  | "gt"
  | "ge";

/** Immutable canonical exact-model field-token filter. */
export interface ProjectedModelFilter<Complete, Owner extends string = string> {
  where(): ProjectedModelFilter<Complete, Owner>;
  where<Attribute extends string, Value>(
    field: FieldToken<Owner, Attribute, Value>,
    comparison: ProjectedManagerComparison,
    value: Value,
  ): ProjectedModelFilter<Complete, Owner>;
  all(): readonly Complete[];
  first(): Complete | null;
  count(): bigint;
  exists(): boolean;
  /** Delete every match through the shared native mutation path. */
  delete(): void;
  /** Replace every match through the shared native mutation path. */
  update(replacement: Complete): WriteResult<Complete>;
  /** The terminals of this filter, explained instead of executed. */
  readonly explain: ProjectedModelFilterExplain<Complete>;
}

/** The terminals of a {@link ProjectedModelFilter}, explained instead of executed. */
export interface ProjectedModelFilterExplain<Complete> {
  all(): ExecutionProgramExplanation;
  first(): ExecutionProgramExplanation;
  count(): ExecutionProgramExplanation;
  exists(): ExecutionProgramExplanation;
  delete(): ExecutionProgramExplanation;
  update(replacement: Complete): ExecutionProgramExplanation;
}

/** The terminals of an {@link OrderedProjectedModelManager}, explained instead of executed. */
export interface OrderedProjectedModelManagerExplain<Complete>
  extends ProjectedModelManagerExplain<Complete> {
  updateMany(updates: readonly ProjectedBatchUpdate<Complete>[]): ExecutionProgramExplanation;
  deleteMany(iids: readonly Iid[]): ExecutionProgramExplanation;
}

/** Native batch-complete manager surface for every generated package. */
export interface OrderedProjectedModelManager<
  Complete,
  Owner extends string = string,
>
  extends ProjectedModelManager<Complete> {
  updateMany(
    updates: readonly ProjectedBatchUpdate<Complete>[],
  ): BatchWriteResult<Complete>;
  /** Permanent redirect to `filter({ iid__in: iids }).delete()`. */
  deleteMany(iids: readonly Iid[]): void;
  readonly explain: OrderedProjectedModelManagerExplain<Complete>;
  filter(
    filters: ProjectedManagerKeywords,
  ): OrderedProjectedModelManager<Complete, Owner>;
  where(): ProjectedModelFilter<Complete, Owner>;
  where<Attribute extends string, Value>(
    field: FieldToken<Owner, Attribute, Value>,
    comparison: ProjectedManagerComparison,
    value: Value,
  ): ProjectedModelFilter<Complete, Owner>;
}

/** Model token whose manager retains the ordered successor batch surface. */
export type OrderedModelToken<
  Id extends string,
  Complete,
  CreateFactory,
  ReferenceFactory,
  Fields extends object,
  Roles extends object,
> = Omit<
  ModelToken<Id, Complete, CreateFactory, ReferenceFactory, Fields, Roles>,
  "manager"
> & {
  readonly manager: (
    connection: RuntimeProjectionConnection,
  ) => OrderedProjectedModelManager<Complete, Id>;
};

type OrderedProjectedEnvelope = NativeProjectedValueEnvelope;
retainDecodedSnapshot = <Complete>(
  projection: InstalledRuntimeProjection,
  value: Complete,
): Complete => {
  projectedFacadeProofs.set(value as object, projection.detachedSnapshotProof());
  return value;
};
const orderedModelDefinitions = new Map<
  string,
  ModelDefinition<string, object, object>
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
  definition: ModelDefinition<string, object, object>,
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

function orderedRoleProofs(
  typeKey: string,
  value: unknown,
): (ProjectedFacadeProof | null)[] {
  assertRecord(value, "ordered projected create");
  const entry = runtimeModels.get(typeKey);
  if (entry === undefined) {
    throw new TypeError("ordered projected manager has no model definition");
  }
  const proofs: (ProjectedFacadeProof | null)[] = [];
  for (const member of entry.definition.createMembers) {
    if (member.accepted === undefined) continue;
    const nested = value[member.name];
    if (nested === undefined || nested === null) continue;
    const values: readonly unknown[] = Array.isArray(nested) ? nested : [nested];
    for (const candidate of values) {
      assertRecord(candidate, `ordered role ${member.name}`);
      proofs.push(projectedFacadeProofs.get(candidate) ?? null);
    }
  }
  return proofs;
}

function hydrateOrderedProjectedEnvelope<Complete>(
  envelope: OrderedProjectedEnvelope,
  expectedTypeKey?: string,
): Complete {
  const wire = parseProjectedWire(JSON.parse(envelope.json) as unknown);
  const value = hydrateOrderedProjectedWire<Complete>(
    wire,
    expectedTypeKey,
    () => envelope.rootProof(),
    (roleName, playerIndex) => envelope.roleProof(roleName, playerIndex),
  );
  return retainDeletedSnapshot(value, envelope);
}

function hydrateOrderedProjectedWire<Complete>(
  wire: ProjectedWire,
  expectedTypeKey: string | undefined,
  rootProof: () => ProjectedFacadeProof,
  roleProof: (roleName: string, playerIndex: number) => ProjectedFacadeProof,
): Complete {
  let concreteTypeKey = expectedTypeKey;
  const expected = expectedTypeKey === undefined ? undefined : runtimeModels.get(expectedTypeKey);
  if (expected !== undefined && expectedTypeKey !== undefined && wire.typeKey !== expectedTypeKey) {
    const metadata = expected.definition.metadata;
    assertRecord(metadata, "generated model metadata");
    const declaration = metadata["declaration"];
    assertRecord(declaration, "generated model declaration");
    const actual = runtimeModels.get(wire.typeKey);
    if (declaration["is_abstract"] === true && actual !== undefined && nominalUpcastTypeKeys(actual).has(expectedTypeKey)) {
      concreteTypeKey = wire.typeKey;
    }
  }
  const hydrated = hydrateProjectedValue(wire, concreteTypeKey);
  return retainProjectedProofs(
    wire,
    hydrated,
    rootProof,
    roleProof,
  ) as Complete;
}



function orderedProjectedManager<Complete, Owner extends string>(
  typeKey: Owner,
  connection: RuntimeProjectionConnection,
): OrderedProjectedModelManager<Complete, Owner> {
  const projection = requireProjection();
  return orderedProjectedManagerForNative(
    typeKey,
    projection.manager(typeKey, connection),
  );
}

function exactOrderedModelWire(typeKey: string, instance: unknown, operation: string): ProjectedWire {
  requireLiveSnapshot(instance);
  const wire = lowerProjectedValue(instance);
  if (wire.typeKey !== typeKey || wire.form !== "complete") {
    throw new TypeError(
      `projected ${operation} requires the manager's exact complete model`,
    );
  }
  return wire;
}

// Argument lowering shared by each manager terminal and its explain twin.
function singleWriteArgs(
  typeKey: string,
  instance: unknown,
  operation: string,
): [string, (ProjectedFacadeProof | null)[]] {
  const wire = exactOrderedModelWire(typeKey, instance, operation);
  return [JSON.stringify(wire), orderedRoleProofs(typeKey, instance)];
}

function createRows<Complete>(typeKey: string, instances: readonly Complete[], operation: string) {
  if (!Array.isArray(instances)) {
    throw new TypeError(`projected manager ${operation} requires an array`);
  }
  return (index: number) => {
    const instance = instances[index] as Complete;
    const wire = exactOrderedModelWire(typeKey, instance, operation);
    return {
      instanceJson: JSON.stringify(wire),
      proofs: orderedRoleProofs(typeKey, instance),
    };
  };
}

function updateRows<Complete>(typeKey: string, updates: readonly ProjectedBatchUpdate<Complete>[]) {
  if (!Array.isArray(updates)) {
    throw new TypeError("projected manager updateMany requires an array");
  }
  return (index: number) => {
    const update = updates[index] as ProjectedBatchUpdate<Complete>;
    if (!Array.isArray(update) || update.length !== 2) {
      throw new TypeError(
        "projected manager updateMany requires [iid, replacement] rows",
      );
    }
    const [iid, replacement] = update;
    const identity = iidText(iid);
    const wire = exactOrderedModelWire(typeKey, replacement, "updateMany");
    return {
      iid: identity,
      instanceJson: JSON.stringify(wire),
      proofs: orderedRoleProofs(typeKey, replacement),
    };
  };
}

function iidRows(iids: readonly Iid[]): (index: number) => string {
  if (!Array.isArray(iids)) {
    throw new TypeError("projected manager deleteMany requires an array");
  }
  return (index) => iidText(iids[index] as Iid);
}

function deleteIid(typeKey: string, instanceOrIid: unknown): string {
  if (instanceOrIid === undefined) throw new TypeError("delete requires an attached model or Iid");
  requireLiveSnapshot(instanceOrIid);
  const iid = instanceOrIid instanceof Iid
    ? iidText(instanceOrIid)
    : exactOrderedModelWire(typeKey, instanceOrIid, "delete").iid;
  if (iid === null) {
    throw new TypeError("projected manager delete requires an attached TypeDB IID");
  }
  return iid;
}

function explained(json: () => string): ExecutionProgramExplanation {
  return projectedManagerNativeCall(() => JSON.parse(json()) as ExecutionProgramExplanation);
}

function orderedProjectedManagerExplain<Complete>(
  typeKey: string,
  native: NativeProjectedManager,
  filtered: boolean,
): OrderedProjectedModelManagerExplain<Complete> {
  return Object.freeze({
    insert(instance: Complete): ExecutionProgramExplanation {
      const [json, proofs] = singleWriteArgs(typeKey, instance, "insert");
      return explained(() => native.explainSingleWriteProjected("insert", json, proofs));
    },
    insertMany(instances: readonly Complete[]): ExecutionProgramExplanation {
      const rowAt = createRows(typeKey, instances, "insertMany");
      return explained(() => native.explainWriteManyProjected("insert", instances.length, rowAt));
    },
    put(instance: Complete): ExecutionProgramExplanation {
      const [json, proofs] = singleWriteArgs(typeKey, instance, "put");
      return explained(() => native.explainSingleWriteProjected("put", json, proofs));
    },
    putMany(instances: readonly Complete[]): ExecutionProgramExplanation {
      const rowAt = createRows(typeKey, instances, "putMany");
      return explained(() => native.explainWriteManyProjected("put", instances.length, rowAt));
    },
    update(iidOrReplacement: Iid | Complete, replacement?: Complete): ExecutionProgramExplanation {
      if (arguments.length === 1) {
        if (!filtered) throw new TypeError("update(replacement) requires an explicit manager filter");
        return orderedProjectedFilterForNative<Complete, string>(typeKey,
          projectedManagerNativeCall(() => native.managerFilter())).explain.update(iidOrReplacement as Complete);
      }
      const identity = iidText(iidOrReplacement as Iid);
      if (replacement === undefined) throw new TypeError("update requires a complete replacement");
      const [json, proofs] = singleWriteArgs(typeKey, replacement, "update");
      return explained(() => native.explainUpdateProjected(identity, json, proofs));
    },
    updateMany(updates: readonly ProjectedBatchUpdate<Complete>[]): ExecutionProgramExplanation {
      const rowAt = updateRows(typeKey, updates);
      return explained(() => native.explainWriteManyProjected("update", updates.length, rowAt));
    },
    delete(instanceOrIid?: Complete | Iid): ExecutionProgramExplanation {
      if (arguments.length === 0) {
        if (!filtered) throw new TypeError("delete() requires an explicit manager filter");
        return explained(() => native.managerFilter().explainDelete());
      }
      const iid = deleteIid(typeKey, instanceOrIid);
      return explained(() => native.explainDeleteByIid(iid));
    },
    deleteReturning(iid: Iid): ExecutionProgramExplanation {
      return explained(() => native.explainDeleteReturning([iidText(iid)]));
    },
    deleteManyReturning(iids: readonly Iid[]): ExecutionProgramExplanation {
      return explained(() => native.explainDeleteReturning(iids.map(iidText)));
    },
    deleteMany(iids: readonly Iid[]): ExecutionProgramExplanation {
      const rowAt = iidRows(iids);
      return explained(() => native.explainDeleteManyProjected(iids.length, rowAt));
    },
    getByIid(iid: Iid): ExecutionProgramExplanation {
      return explained(() => native.explainGetByIid(iidText(iid)));
    },
    all: () => explained(() => native.explainRead("all")),
    first: () => explained(() => native.explainRead("first")),
    count: () => explained(() => native.explainRead("count")),
    exists: () => explained(() => native.explainRead("exists")),
  });
}

function orderedProjectedManagerForNative<Complete, Owner extends string>(
  typeKey: Owner,
  native: NativeProjectedManager,
  filtered = false,
): OrderedProjectedModelManager<Complete, Owner> {
  return Object.freeze({
    get explain(): OrderedProjectedModelManagerExplain<Complete> {
      return orderedProjectedManagerExplain<Complete>(typeKey, native, filtered);
    },
    insert(instance: Complete): WriteResult<Complete> {
      const [json, proofs] = singleWriteArgs(typeKey, instance, "insert");
      return projectedManagerNativeCall(() => native.insertProjected<Complete>(json, proofs));
    },
    insertMany(instances: readonly Complete[]): BatchWriteResult<Complete> {
      const rowAt = createRows(typeKey, instances, "insertMany");
      return projectedManagerNativeCall(() => native.insertManyProjected<Complete>(instances.length, rowAt));
    },
    put(instance: Complete): WriteResult<Complete> {
      const [json, proofs] = singleWriteArgs(typeKey, instance, "put");
      return projectedManagerNativeCall(() => native.putProjected<Complete>(json, proofs));
    },
    putMany(instances: readonly Complete[]): BatchWriteResult<Complete> {
      const rowAt = createRows(typeKey, instances, "putMany");
      return projectedManagerNativeCall(() => native.putManyProjected<Complete>(instances.length, rowAt));
    },
    update(iidOrReplacement: Iid | Complete, replacement?: Complete): WriteResult<Complete> {
      if (arguments.length === 1) {
        if (!filtered) throw new TypeError("update(replacement) requires an explicit manager filter");
        return orderedProjectedFilterForNative<Complete, Owner>(typeKey,
          projectedManagerNativeCall(() => native.managerFilter())).update(iidOrReplacement as Complete);
      }
      const identity = iidText(iidOrReplacement as Iid);
      if (replacement === undefined) throw new TypeError("update requires a complete replacement");
      const [json, proofs] = singleWriteArgs(typeKey, replacement, "update");
      return projectedManagerNativeCall(() => native.updateProjected<Complete>(identity, json, proofs));
    },
    updateMany(
      updates: readonly ProjectedBatchUpdate<Complete>[],
    ): BatchWriteResult<Complete> {
      const rowAt = updateRows(typeKey, updates);
      return projectedManagerNativeCall(() => native.updateManyProjected<Complete>(updates.length, rowAt));
    },
    delete(instanceOrIid?: Complete | Iid): void {
      if (arguments.length === 0) {
        if (!filtered) throw new TypeError("delete() requires an explicit manager filter");
        return projectedManagerNativeCall(() => native.managerFilter().delete());
      }
      const iid = deleteIid(typeKey, instanceOrIid);
      projectedManagerNativeCall(() => native.deleteByIid(iid));
    },
    deleteReturning(iid: Iid): WriteResult<Complete> {
      return projectedManagerNativeCall(() => native.deleteByIidReturning<Complete>(iidText(iid)));
    },
    deleteManyReturning(iids: readonly Iid[]): BatchWriteResult<Complete> {
      return projectedManagerNativeCall(() => native.deleteManyReturning<Complete>(iids.map(iidText)));
    },
    deleteMany(iids: readonly Iid[]): void {
      const rowAt = iidRows(iids);
      projectedManagerNativeCall(() => native.deleteManyProjected(iids.length, rowAt));
    },
    filter(
      filters: ProjectedManagerKeywords,
    ): OrderedProjectedModelManager<Complete, Owner> {
      if (
        filters === null ||
        typeof filters !== "object" ||
        Array.isArray(filters)
      ) {
        throw new TypeError(
          "projected manager filters require a string-keyed object",
        );
      }
      const entries = Object.entries(filters);
      const lowered: { readonly name: string; readonly value: unknown }[] = [];
      for (const [name, value] of entries) {
        if (["iid", "_iid", "iid__eq", "_iid__eq"].includes(name)) {
          lowered.push({ name, value: iidText(value as Iid) });
        } else if (["iid__in", "_iid__in"].includes(name)) {
          if (!Array.isArray(value)) {
            throw new TypeError("IID list filters require an array of Iid values");
          }
          lowered.push({ name, value: value.map(iidText) });
        } else {
          lowered.push({ name, value: lowerManagerFilterValue(value) });
        }
      }
      return orderedProjectedManagerForNative(
        typeKey,
        projectedManagerNativeCall(() => native.filterEntriesJson(JSON.stringify(lowered))),
        true,
      );
    },
    where<Attribute extends string, Value>(
      field?: FieldToken<Owner, Attribute, Value>,
      comparison?: ProjectedManagerComparison,
      value?: Value,
    ): ProjectedModelFilter<Complete, Owner> {
      const filter = orderedProjectedFilterForNative<Complete, Owner>(
        typeKey,
        projectedManagerNativeCall(() => native.managerFilter()),
      );
      if (field === undefined) {
        if (comparison !== undefined || value !== undefined) {
          throw new TypeError("empty manager where accepts no comparison or value");
        }
        return filter;
      }
      if (comparison === undefined || arguments.length !== 3) {
        throw new TypeError(
          "manager where requires a field token, comparison, and exact value",
        );
      }
      return filter.where(field, comparison, value as Value);
    },
    getByIid(iid: Iid): Complete | null {
      const envelope = projectedManagerNativeCall(() => native.getByIidProjected(iidText(iid)));
      return envelope === null
        ? null
        : hydrateOrderedProjectedEnvelope(envelope, typeKey);
    },
    all(): readonly Complete[] {
      return Object.freeze(projectedManagerNativeCall(() => native.allProjected())
        .map((envelope) => hydrateOrderedProjectedEnvelope<Complete>(envelope, typeKey)));
    },
    first(): Complete | null {
      const envelope = projectedManagerNativeCall(() => native.firstProjected());
      return envelope === null ? null : hydrateOrderedProjectedEnvelope<Complete>(envelope, typeKey);
    },
    count(): bigint {
      return projectedManagerNativeCall(() => native.count());
    },
    exists(): boolean {
      return projectedManagerNativeCall(() => native.exists());
    },
  });
}

type OrderedNativeManagerFilter = ReturnType<
  NativeProjectedManager["managerFilter"]
>;

function orderedProjectedFilterForNative<
  Complete,
  Owner extends string,
>(
  typeKey: Owner,
  native: OrderedNativeManagerFilter,
): ProjectedModelFilter<Complete, Owner> {
  return Object.freeze({
    where<Attribute extends string, Value>(
      field?: FieldToken<Owner, Attribute, Value>,
      comparison?: ProjectedManagerComparison,
      value?: Value,
    ): ProjectedModelFilter<Complete, Owner> {
      if (field === undefined) {
        if (comparison !== undefined || value !== undefined) {
          throw new TypeError("empty manager where accepts no comparison or value");
        }
        return orderedProjectedFilterForNative(typeKey, native);
      }
      if (comparison === undefined || arguments.length !== 3) {
        throw new TypeError(
          "manager where requires a field token, comparison, and exact value",
        );
      }
      const definition = fieldTokenStates.get(field);
      if (definition === undefined) {
        return projectedManagerNativeCall(() => native.rejectForeignFieldToken());
      }
      const wire = lowerProjectedValue(value);
      return orderedProjectedFilterForNative(
        typeKey,
        projectedManagerNativeCall(() =>
          native.andProjected(
            definition.owner,
            definition.attribute,
            comparison,
            JSON.stringify(wire),
          ),
        ),
      );
    },
    get explain(): ProjectedModelFilterExplain<Complete> {
      return Object.freeze({
        all: () => explained(() => native.explainRead("all")),
        first: () => explained(() => native.explainRead("first")),
        count: () => explained(() => native.explainRead("count")),
        exists: () => explained(() => native.explainRead("exists")),
        delete: () => explained(() => native.explainDelete()),
        update(replacement: Complete): ExecutionProgramExplanation {
          const [json, proofs] = singleWriteArgs(typeKey, replacement, "update");
          return explained(() => native.explainUpdateProjected(json, proofs));
        },
      });
    },
    update(replacement: Complete): WriteResult<Complete> {
      const [json, proofs] = singleWriteArgs(typeKey, replacement, "update");
      return projectedManagerNativeCall(() => native.updateProjected<Complete>(json, proofs));
    },
    delete(): void {
      projectedManagerNativeCall(() => native.delete());
    },
    all(): readonly Complete[] {
      return Object.freeze(
        projectedManagerNativeCall(() => native.allProjected())
          .map((envelope) =>
            hydrateOrderedProjectedEnvelope<Complete>(envelope, typeKey),
          ),
      );
    },
    first(): Complete | null {
      const envelope = projectedManagerNativeCall(() => native.firstProjected());
      return envelope === null
        ? null
        : hydrateOrderedProjectedEnvelope<Complete>(envelope, typeKey);
    },
    count(): bigint {
      return projectedManagerNativeCall(() => native.count());
    },
    exists(): boolean {
      return projectedManagerNativeCall(() => native.exists());
    },
  });
}

/** @internal Define an ordered model whose create facet uses common native admission. */
export function defineOrderedModel<
  Id extends string,
  Complete,
  CreateFactory,
  ReferenceFactory,
  Fields extends object,
  Roles extends object,
  Authoring extends object = {},
>(
  definition: ModelDefinition<Id, Fields, Roles>,
  authoring?: (token: OrderedModelToken<Id, Complete, CreateFactory, ReferenceFactory, Fields, Roles>) => Authoring,
): OrderedModelToken<
  Id,
  Complete,
  CreateFactory,
  ReferenceFactory,
  Fields,
  Roles
> & Authoring {
  const original = defineModel<
    Id,
    Complete,
    CreateFactory,
    ReferenceFactory,
    Fields,
    Roles
  >(definition);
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
  descriptors["manager"] = {
    ...descriptors["manager"],
    value: (
      connection: RuntimeProjectionConnection,
    ): OrderedProjectedModelManager<Complete, Id> =>
      orderedProjectedManager(definition.typeKey, connection),
  };
  const token = Object.create(
    Object.getPrototypeOf(original),
    descriptors,
  ) as OrderedModelToken<
    Id,
    Complete,
    CreateFactory,
    ReferenceFactory,
    Fields,
    Roles
  >;
  const entry = runtimeModels.get(definition.typeKey);
  if (entry === undefined || entry.token !== original) {
    throw new TypeError("ordered model token registration is inconsistent");
  }
  runtimeModels.set(definition.typeKey, { ...entry, token });
  orderedModelDefinitions.set(definition.typeKey, definition);

  if (authoring !== undefined) Object.assign(token, authoring(token));
  Object.freeze(token);
  return token as typeof token & Authoring;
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
    projectedBatchMaterializer: materializeProjectedBatch,
  });
  const authority = installGeneratedSchemaAuthority({
    schemaAuthorityJson,
    semanticFingerprintJson,
  });
  installedProjection = projection;
  installedQueryAuthority = authority;
}


export { __installOrderedRuntimeProjectionPackage as __installRuntimeProjectionPackage };
