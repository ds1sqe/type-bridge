/// <reference types="node" preserve="true" />
/**
 * Not public. Generated packages build on this entry, and the 2.x surfaces
 * (managers, the query session, plan recording, staged transactions) stay
 * here for the conformance producers until they re-record on step values.
 */
export * from "./projection.js";
export * from "./plan.js";
export * from "./plan-values.js";
export * from "./staged-transaction.js";
export * from "./staging.js";
export * from "./eager.js";
export {
  bindStepPackage,
  defineModel,
  fireSteps,
  stepFunction,
  type StepAttributeDomain,
  type StepConnection,
  type StepFieldSpec,
  type StepModelSpec,
  type StepPackage,
  type StepRoleSpec,
} from "../steps.js";
