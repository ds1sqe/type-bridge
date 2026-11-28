import { Iid } from "@type-bridge/node";
import { Archive, Marker, Name, NameValue, type MarkerRef } from "./generated_blockers/src/legacy.js";

const name = Name.create("marker");
const marker: Marker = Marker.create({
  name_: name,
  nameValue: NameValue.create("label"),
  aliases: [],
  revision: null,
});
const reference: MarkerRef = Marker.reference(new Iid("0xa1"), { name_: name });
const archive: Archive = Archive.create({
  name_: [marker, marker, marker],
  nameValue: [],
  reference_: [],
});
const key: Name = marker.name_;
void reference;
void archive;
void key;
// @ts-expect-error Physical labels do not replace canonical projected member names.
Marker.create({ name, nameValue: NameValue.create("label"), aliases: [], revision: null });

import { Powertrain, PowertrainReferenceValue, type PowertrainRef } from "./generated_blockers/src/legacy.js";
const engineValue: PowertrainReferenceValue = PowertrainReferenceValue.create("engine-1");
const engine: Powertrain = Powertrain.create({ powertrainRef: engineValue });
const engineRef: PowertrainRef = Powertrain.reference(new Iid("0x501"), { powertrainRef: engineValue });
const engineField: PowertrainReferenceValue = engine.powertrainRef;
void engineRef;
void engineField;
