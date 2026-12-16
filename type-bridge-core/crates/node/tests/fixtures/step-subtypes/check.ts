import { Observation, Vendor } from "./index.js";

// @ts-expect-error a zoned datetime key cannot pin a single model
Observation.get;
Observation.exact().where(Observation.exact_.eq("seen"));
Observation.where(Observation.recordedAt.eq(new Date()));
// @ts-expect-error Vendor inherits the multi-valued tag field even when the row omits it
Vendor.put([{ code: "v", title: "vendor" }]);
