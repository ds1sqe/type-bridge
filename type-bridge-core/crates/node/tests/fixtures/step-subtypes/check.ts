import { Observation } from "./index.js";

// @ts-expect-error a zoned datetime key cannot pin a single model
Observation.get;
Observation.exact().where(Observation.exact_.eq("seen"));
Observation.where(Observation.recordedAt.eq(new Date()));
