// Escaped step members read the schema member their label names: a field
// keeps the plain label, and a role with the same label as a field is
// numbered. The statement's TypeQL shows which member each one reads.
import assert from "node:assert/strict";

import { Named } from "./generated_plan_names/dist/index.js";
import { Sample, Shared } from "./generated_reserved/dist/index.js";

const typeql = (statement) => String(statement.explain()).split("\n")[0];

assert.match(
  typeql(Shared.where(Shared.select_.eq("s"), Shared.x.ge(1n))),
  /\$shared has select \$shared_select; \$shared has x \$shared_x;/,
);
const sample = Sample.where(Sample.type_.eq("t"));
assert.match(
  typeql(Shared.where(Shared.select__2.eq(sample), Shared.x_2.eq(sample))),
  /\$shared isa shared, links \(select: \$sample, x: \$sample\);/,
);
// A field named as a step model's member (`set`) is spelled `set_`.
assert.match(typeql(Named.get("key").where(Named.set_.eq("old"))), /\$named has set \$named_set;/);
// A wrong value for an escaped field names the schema's label.
assert.throws(
  () => Shared.select_.eq(1n),
  (error) => error.code === "wrong_scalar_domain" && error.path.at(-1).value.attribute === "select",
);
console.log("reserved member runtime check passed");
