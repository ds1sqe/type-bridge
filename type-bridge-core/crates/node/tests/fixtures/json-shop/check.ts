import { Item } from "./index.js";

declare const feed: string;
declare const stored: Item;
// A loaded model and a read model are written whole.
Item.put(Item.fromJson(feed));
Item.insert(stored);
const printed: string = Item.toJson(stored);
void printed;
// @ts-expect-error toJson prints a read model, not the JSON text
Item.toJson(feed);
