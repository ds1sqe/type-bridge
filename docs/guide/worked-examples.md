# Worked examples

Follow a step statement through its plans, lowered TypeQL and hydrated
generated models in Python, TypeScript, Rust and C. The examples
use the shop `Account`, `Item` and `OrderLine` schema, extended with abstract
`Document` and its `Report` and `Memo` subtypes for delete returning.

## Run the walkthrough

From a configured source checkout, install the locked Python development and
Node dependencies (`uv sync --extra dev` and `npm ci --prefix
type-bridge-core/crates/node`). Use TypeDB 3.16 starting with `3.16.0-rc0`.
TypeBridge 3.0 refuses older servers at connect. With the server running,
set the connection details and run the walkthrough.

```bash
export TYPEDB_ADDRESS=127.0.0.1:1729
export TYPEDB_HTTP_PORT=8000
export TYPEDB_USERNAME=admin
export TYPEDB_PASSWORD=password
export TYPE_BRIDGE_WALKTHROUGH_DATABASE_PREFIX=walkthrough_
bash scripts/walkthrough.sh
```

The runner generates all four packages and builds their source-tree consumers.
It writes one JSON-line transcript per SDK under the printed output directory.
Use `--output path` to choose a new directory, or `--sdk python` (and the other
SDK names) for a focused run. Each SDK gets a fresh database, which cleanup
normally deletes by its exact name. After a failed child, the runner prints the
database name and failure, then tries three delayed fresh read transactions. Each probe uses a fresh
driver with a 1-second request timeout, no failover retries, and a 1-second
transaction lifetime.
It deletes only after a read opens and closes successfully, allowing the server
to release the child's transactions first. If every probe fails, the runner
leaves the named database and exits nonzero; clean it up after the server has
recovered. `TMPDIR`, `CARGO_TARGET_DIR` and `CARGO_BUILD_JOBS` control local build
storage and concurrency.

The programs live in `examples/walkthrough/{python,typescript,rust,c}/`.
Their source files contain the connection setup, output helpers and C's
checked `OK(...)` wrapper.
Each call below is the statement its program runs.
For Rust imports and result types, see [Rust plans as step values](rust.md#plans).

## Reading the output

Each case prints its code, plans, TypeQL and typed model fields in that
order. The plans are the canonical plan bytes of each statement, in execution
order, omitting transported input rows. The TypeQL is each statement's
`explain()` text; the programs compare it with the provider TRACE events
captured at dispatch. In model reads, `{hydration_iids}` marks the match stage
built from the preceding selection. Several dispatches can use the same
template. Step results do not keep TypeDB's answer documents, so only the
unchecked raw query shows one.

The comparator checks plans and TypeQL across all four SDKs byte for byte,
and compares typed fields after replacing IIDs with ordinals. Role players are
displayed as type and IID references. Each section shows the recorded
TypeScript, Rust and C calls with their shared output. The comparator also
checks the recorded [Python calls](../development/walkthrough-python.md)
byte for byte. For a purchase using Python model steps, see
[An atomic purchase](models.md#an-atomic-purchase).
Large result blocks show a summary. The transcripts retain every row.
See [Debugging plans](debugging.md) for TRACE and explanation details.

## Purchase

Start with account `A1` holding a balance of 10 and item `I1` costing 3, with stock 5. Match both, require stock and sufficient balance, subtract one item and its price, then insert order line `O1`. The steps form one plan, sent as one statement and committed in one transaction. The answer is the new order line.

### Typescript

<!-- walkthrough:purchase:call:typescript -->
```typescript
const item = Item.get("I1").where(Item.stock.gt(0n));
const buyer = Account.get("A1").where(Account.balance.ge(item.price));
const bought = await db.write(plan(
  buyer,
  item.set({ stock: item.stock.sub(1n) }),
  buyer.set({ balance: buyer.balance.sub(item.price) }),
  OrderLine.insert({ orderId: "O1", quantity: 1n, buyer, item }),
));
```

### Rust

<!-- walkthrough:purchase:call:rust -->
```rust
let item = Item::get("I1").where_(Item::STOCK.gt(0));
let buyer = Account::get("A1").where_(Account::BALANCE.ge(item.price()));
let bought: Vec<OrderLine> = db.write(plan((
    buyer.clone(),
    item.set(Item::STOCK, item.stock() - 1),
    buyer.set(Account::BALANCE, buyer.balance() - item.price()),
    OrderLine::insert().order_id("O1").quantity(1).buyer(&buyer).item(&item),
))).await?;
```

### C

<!-- walkthrough:purchase:call:c -->
```c
tb_walkthrough_item_handle_t item;
tb_walkthrough_account_handle_t buyer;
tb_step_t steps[4];
OK(tb_walkthrough_item_get(p, "I1", &item));
OK(tb_walkthrough_item_where(
    p, &item, tb_integer_64_gt(tb_walkthrough_item_plan_stock(p, item), tb_integer_64(0))));
OK(tb_walkthrough_account_get(p, "A1", &buyer));
OK(tb_walkthrough_account_where(p, &buyer,
                                tb_integer_64_ge(tb_walkthrough_account_plan_balance(p, buyer),
                                                 tb_walkthrough_item_plan_price(p, item))));
OK(tb_walkthrough_account_rows(p, buyer, &steps[0]));
tb_walkthrough_item_set_t take = {
    .stock = tb_integer_64_sub(tb_walkthrough_item_plan_stock(p, item), tb_integer_64(1))};
OK(tb_walkthrough_item_set(p, item, &take, &steps[1]));
tb_walkthrough_account_set_t pay = {
    .balance = tb_integer_64_sub(tb_walkthrough_account_plan_balance(p, buyer),
                                 tb_walkthrough_item_plan_price(p, item))};
OK(tb_walkthrough_account_set(p, buyer, &pay, &steps[2]));
tb_walkthrough_order_line_values_t order = {.order_id = "O1", .has_order_id = true,
                                            .quantity = 1, .has_quantity = true,
                                            .buyer = buyer, .item = item};
OK(tb_walkthrough_order_line_insert(p, &order, &steps[3], NULL));
OK(type_bridge_database_write(database, p, steps, 4, TYPE_BRIDGE_PLAN_STEP_ROWS, &bought,
                              &diagnostics));
```

### Plan

<!-- walkthrough:purchase:plan -->
```json
[
  {
    "bindings": [
      {
        "id": 0,
        "variable": "account"
      },
      {
        "id": 1,
        "variable": "account_account_id"
      },
      {
        "id": 2,
        "variable": "account_balance"
      },
      {
        "id": 3,
        "variable": "item"
      },
      {
        "id": 4,
        "variable": "item_price"
      },
      {
        "id": 5,
        "variable": "item_sku"
      },
      {
        "id": 6,
        "variable": "item_stock"
      },
      {
        "id": 7,
        "variable": "item_stock_2"
      },
      {
        "id": 8,
        "variable": "item_stock_3"
      },
      {
        "id": 9,
        "variable": "account_balance_2"
      },
      {
        "id": 10,
        "variable": "item_price_2"
      },
      {
        "id": 11,
        "variable": "account_balance_3"
      },
      {
        "id": 12,
        "variable": "order_line"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "stock",
        "value_type": "long"
      },
      {
        "id": 1,
        "optional": false,
        "public_name": "account_id",
        "value_type": "string"
      },
      {
        "id": 2,
        "optional": false,
        "public_name": "sku",
        "value_type": "string"
      },
      {
        "id": 3,
        "optional": false,
        "public_name": "stock_2",
        "value_type": "long"
      },
      {
        "id": 4,
        "optional": false,
        "public_name": "order_id",
        "value_type": "string"
      },
      {
        "id": 5,
        "optional": false,
        "public_name": "quantity",
        "value_type": "long"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "match",
        "patterns": [
          {
            "binding": 0,
            "include_subtypes": true,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "account"
            }
          },
          {
            "binding": 3,
            "include_subtypes": true,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          },
          {
            "attribute": 1,
            "attribute_id": "account-id",
            "kind": "has",
            "owner": 0
          },
          {
            "attribute": 2,
            "attribute_id": "balance",
            "kind": "has",
            "owner": 0
          },
          {
            "attribute": 4,
            "attribute_id": "price",
            "kind": "has",
            "owner": 3
          },
          {
            "attribute": 5,
            "attribute_id": "sku",
            "kind": "has",
            "owner": 3
          },
          {
            "attribute": 6,
            "attribute_id": "stock",
            "kind": "has",
            "owner": 3
          },
          {
            "attribute": 7,
            "attribute_id": "stock",
            "kind": "has",
            "owner": 3
          },
          {
            "binding": 8,
            "expr": {
              "kind": "arith",
              "value": {
                "lhs": {
                  "kind": "operand",
                  "value": {
                    "binding": 6,
                    "kind": "binding"
                  }
                },
                "op": "sub",
                "rhs": {
                  "kind": "operand",
                  "value": {
                    "column": 0,
                    "kind": "input"
                  }
                }
              }
            },
            "kind": "let"
          },
          {
            "comparator": "equal",
            "kind": "value",
            "left": {
              "binding": 1,
              "kind": "binding"
            },
            "right": {
              "column": 1,
              "kind": "input"
            }
          },
          {
            "comparator": "equal",
            "kind": "value",
            "left": {
              "binding": 5,
              "kind": "binding"
            },
            "right": {
              "column": 2,
              "kind": "input"
            }
          },
          {
            "comparator": "greater",
            "kind": "value",
            "left": {
              "binding": 7,
              "kind": "binding"
            },
            "right": {
              "column": 3,
              "kind": "input"
            }
          },
          {
            "comparator": "greater_or_equal",
            "kind": "value",
            "left": {
              "binding": 2,
              "kind": "binding"
            },
            "right": {
              "binding": 4,
              "kind": "binding"
            }
          }
        ]
      },
      {
        "kind": "update",
        "sets": [
          {
            "field": {
              "attribute": "stock",
              "owner": {
                "kind": "entity",
                "label": "item"
              }
            },
            "kind": "field",
            "operand": {
              "binding": 8,
              "kind": "binding"
            },
            "owner": 3
          }
        ]
      },
      {
        "kind": "match",
        "patterns": [
          {
            "attribute": 9,
            "attribute_id": "balance",
            "kind": "has",
            "owner": 0
          },
          {
            "attribute": 10,
            "attribute_id": "price",
            "kind": "has",
            "owner": 3
          },
          {
            "binding": 11,
            "expr": {
              "kind": "arith",
              "value": {
                "lhs": {
                  "kind": "operand",
                  "value": {
                    "binding": 9,
                    "kind": "binding"
                  }
                },
                "op": "sub",
                "rhs": {
                  "kind": "operand",
                  "value": {
                    "binding": 10,
                    "kind": "binding"
                  }
                }
              }
            },
            "kind": "let"
          }
        ]
      },
      {
        "kind": "update",
        "sets": [
          {
            "field": {
              "attribute": "balance",
              "owner": {
                "kind": "entity",
                "label": "account"
              }
            },
            "kind": "field",
            "operand": {
              "binding": 11,
              "kind": "binding"
            },
            "owner": 0
          }
        ]
      },
      {
        "kind": "insert",
        "things": [
          {
            "binding": 12,
            "fields": [
              [
                {
                  "attribute": "order-id",
                  "owner": {
                    "kind": "relation",
                    "label": "order-line"
                  }
                },
                {
                  "column": 4,
                  "kind": "input"
                }
              ],
              [
                {
                  "attribute": "quantity",
                  "owner": {
                    "kind": "relation",
                    "label": "order-line"
                  }
                },
                {
                  "column": 5,
                  "kind": "input"
                }
              ]
            ],
            "players": [
              [
                {
                  "declaring_relation": "order-line",
                  "label": "buyer"
                },
                0
              ],
              [
                {
                  "declaring_relation": "order-line",
                  "label": "item"
                },
                3
              ]
            ],
            "type_id": {
              "kind": "relation",
              "label": "order-line"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [
          {
            "required": false,
            "role": {
              "declaring_relation": "order-line",
              "label": "buyer"
            }
          },
          {
            "required": false,
            "role": {
              "declaring_relation": "order-line",
              "label": "item"
            }
          }
        ],
        "thing": 12
      }
    ],
    "required_capabilities": [
      "query.expr.sub",
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.let",
      "query.output.rows",
      "query.pattern.has",
      "query.pattern.isa",
      "query.pattern.isa-subtypes",
      "query.pattern.value",
      "query.pipeline.rematch",
      "query.plan",
      "query.plan.v3",
      "query.write.insert",
      "query.write.update"
    ]
  }
]
```

### TypeQL

<!-- walkthrough:purchase:typeql -->
```typeql
given $stock: integer, $account_id: string, $sku: string, $stock_2: integer, $order_id: string, $quantity: integer; match $account isa account; $item isa item; $account has account-id $account_account_id; $account has balance $account_balance; $item has price $item_price; $item has sku $item_sku; $item has stock $item_stock; $item has stock $item_stock_2; $account_account_id == $account_id; $item_sku == $sku; $item_stock_2 > $stock_2; $account_balance >= $item_price; let $item_stock_3 = ($item_stock - $stock); update $item has stock == $item_stock_3; match $account has balance $account_balance_2; $item has price $item_price_2; let $account_balance_3 = ($account_balance_2 - $item_price_2); update $account has balance == $account_balance_3; insert $order_line isa order-line, links (buyer: $account, item: $item), has order-id == $order_id, has quantity == $quantity; match try { $order_line links (buyer: $PlanFetchRole0); 
 $PlanFetchRole0 isa! $PlanFetchRole0Type; 
 let $PlanFetchRole0Iid = iid($PlanFetchRole0); 
 let $PlanFetchRole0Label = label($PlanFetchRole0Type); 
}; try { $order_line links (item: $PlanFetchRole1); 
 $PlanFetchRole1 isa! $PlanFetchRole1Type; 
 let $PlanFetchRole1Iid = iid($PlanFetchRole1); 
 let $PlanFetchRole1Label = label($PlanFetchRole1Type); 
}; fetch { "_iid": iid($order_line), "_type": ( match $order_line isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $order_line.*}, "_role_0_iid": $PlanFetchRole0Iid?, "_role_0_type": $PlanFetchRole0Label?, "_role_0_attributes": {  $PlanFetchRole0?.*}, "_role_1_iid": $PlanFetchRole1Iid?, "_role_1_type": $PlanFetchRole1Label?, "_role_1_attributes": {  $PlanFetchRole1?.*}};
```

### Typed result

<!-- walkthrough:purchase:models -->
```json
[
  {
    "buyer": {
      "iid": "iid:0",
      "type": "account"
    },
    "deleted": false,
    "iid": "iid:1",
    "item": {
      "iid": "iid:2",
      "type": "item"
    },
    "order_id": "O1",
    "quantity": 1,
    "type": "order-line"
  }
]
```

## Delete returning concrete subtypes

`Document` is abstract. `Document.where(..)` matches its concrete `Report` and `Memo` subtypes with status `archived`; the delete returns their generated models. The returned objects retain their concrete types and have `deleted: true`.

### Typescript

<!-- walkthrough:delete_subtypes:call:typescript -->
```typescript
const removed = await db.write(Document.where(Document.status.eq("archived")).delete());
```

### Rust

<!-- walkthrough:delete_subtypes:call:rust -->
```rust
let removed: Vec<DocumentFamily> =
    db.write(Document::where_(Document::STATUS.eq("archived")).delete()).await?;
```

### C

<!-- walkthrough:delete_subtypes:call:c -->
```c
tb_walkthrough_document_handle_t document;
tb_step_t step;
OK(tb_walkthrough_document_all(p, &document));
OK(tb_walkthrough_document_where(
    p, &document,
    tb_string_eq(tb_walkthrough_document_plan_status(p, document), tb_string(text("archived")))));
OK(tb_walkthrough_document_delete(p, document, &step));
OK(type_bridge_database_write(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &removed,
                              &diagnostics));
```

### Plan

<!-- walkthrough:delete_subtypes:plan -->
```json
[
  {
    "bindings": [
      {
        "id": 0,
        "variable": "document"
      },
      {
        "id": 1,
        "variable": "document_status"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "status",
        "value_type": "string"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "match",
        "patterns": [
          {
            "binding": 0,
            "include_subtypes": true,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "document"
            }
          },
          {
            "attribute": 1,
            "attribute_id": "status",
            "kind": "has",
            "owner": 0
          },
          {
            "comparator": "equal",
            "kind": "value",
            "left": {
              "binding": 1,
              "kind": "binding"
            },
            "right": {
              "column": 0,
              "kind": "input"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      },
      {
        "items": [
          {
            "binding": 0,
            "kind": "thing"
          }
        ],
        "kind": "delete"
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.output.rows",
      "query.pattern.has",
      "query.pattern.isa",
      "query.pattern.isa-subtypes",
      "query.pattern.value",
      "query.plan",
      "query.plan.v3",
      "query.write.delete",
      "query.write.delete-snapshot"
    ]
  }
]
```

### TypeQL

<!-- walkthrough:delete_subtypes:typeql -->
```typeql
given $status: string; match $document isa document; $document has status $document_status; $document_status == $status; fetch { "_iid": iid($document), "_type": ( match $document isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $document.*}};

given $status: string; match $document isa document; $document has status $document_status; $document_status == $status; delete $document;
```

### Typed result

<!-- walkthrough:delete_subtypes:models -->
```json
[
  {
    "deleted": true,
    "doc_id": "M1",
    "iid": "iid:0",
    "status": "archived",
    "type": "memo"
  },
  {
    "deleted": true,
    "doc_id": "R1",
    "iid": "iid:1",
    "status": "archived",
    "type": "report"
  }
]
```

## Bulk insert with automatic splitting

Insert 10,000 items, keyed `B0` through `B9999`, with price 3 and stock 10, as one list insert. The SDK splits the rows automatically into three statements. The transcript contains every typed model in input order; the page shows the count, first two records and last record.

### Typescript

<!-- walkthrough:bulk_insert:call:typescript -->
```typescript
const items = await db.write(Item.insert(Array.from({ length: 10_000 }, (_, n) => ({ sku: `B${n}`, price: 3n, stock: 10n }))));
```

### Rust

<!-- walkthrough:bulk_insert:call:rust -->
```rust
let rows = (0..10_000).map(|n| Item::insert(format!("B{n}")).price(3).stock(10));
let items: Vec<Item> = db.write(Item::insert_many(rows)).await?;
```

### C

<!-- walkthrough:bulk_insert:call:c -->
```c
tb_walkthrough_item_values_t *values = calloc(10000, sizeof(*values));
char (*keys)[8] = calloc(10000, sizeof(*keys));
for (size_t n = 0; n < 10000; ++n) {
  snprintf(keys[n], sizeof(*keys), "B%zu", n);
  values[n] = (tb_walkthrough_item_values_t){
      .sku = keys[n], .price = 3, .has_price = true, .stock = 10, .has_stock = true};
}
tb_step_t step;
OK(tb_walkthrough_item_insert_many(p, values, 10000, &step));
OK(type_bridge_database_write(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &items,
                              &diagnostics));
```

### Plan

<!-- walkthrough:bulk_insert:plan -->
```json
[
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "item_price",
        "value_type": "long"
      },
      {
        "id": 1,
        "optional": false,
        "public_name": "item_sku",
        "value_type": "string"
      },
      {
        "id": 2,
        "optional": false,
        "public_name": "item_stock",
        "value_type": "long"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "insert",
        "things": [
          {
            "binding": 0,
            "fields": [
              [
                {
                  "attribute": "price",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 0,
                  "kind": "input"
                }
              ],
              [
                {
                  "attribute": "sku",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 1,
                  "kind": "input"
                }
              ],
              [
                {
                  "attribute": "stock",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 2,
                  "kind": "input"
                }
              ]
            ],
            "players": [],
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.output.rows",
      "query.plan",
      "query.plan.v3",
      "query.write.insert"
    ]
  },
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "item_price",
        "value_type": "long"
      },
      {
        "id": 1,
        "optional": false,
        "public_name": "item_sku",
        "value_type": "string"
      },
      {
        "id": 2,
        "optional": false,
        "public_name": "item_stock",
        "value_type": "long"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "insert",
        "things": [
          {
            "binding": 0,
            "fields": [
              [
                {
                  "attribute": "price",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 0,
                  "kind": "input"
                }
              ],
              [
                {
                  "attribute": "sku",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 1,
                  "kind": "input"
                }
              ],
              [
                {
                  "attribute": "stock",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 2,
                  "kind": "input"
                }
              ]
            ],
            "players": [],
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.output.rows",
      "query.plan",
      "query.plan.v3",
      "query.write.insert"
    ]
  },
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "item_price",
        "value_type": "long"
      },
      {
        "id": 1,
        "optional": false,
        "public_name": "item_sku",
        "value_type": "string"
      },
      {
        "id": 2,
        "optional": false,
        "public_name": "item_stock",
        "value_type": "long"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "insert",
        "things": [
          {
            "binding": 0,
            "fields": [
              [
                {
                  "attribute": "price",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 0,
                  "kind": "input"
                }
              ],
              [
                {
                  "attribute": "sku",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 1,
                  "kind": "input"
                }
              ],
              [
                {
                  "attribute": "stock",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 2,
                  "kind": "input"
                }
              ]
            ],
            "players": [],
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.output.rows",
      "query.plan",
      "query.plan.v3",
      "query.write.insert"
    ]
  }
]
```

### TypeQL

<!-- walkthrough:bulk_insert:typeql -->
```typeql
given $item_price: integer, $item_sku: string, $item_stock: integer; insert $item isa item, has price == $item_price, has sku == $item_sku, has stock == $item_stock; fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};

given $item_price: integer, $item_sku: string, $item_stock: integer; insert $item isa item, has price == $item_price, has sku == $item_sku, has stock == $item_stock; fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};

given $item_price: integer, $item_sku: string, $item_stock: integer; insert $item isa item, has price == $item_price, has sku == $item_sku, has stock == $item_stock; fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};
```

### Typed result

<!-- walkthrough:bulk_insert:models -->
```json
{
  "count": 10000,
  "first": [
    {
      "deleted": false,
      "iid": "iid:0",
      "price": 3,
      "sku": "B0",
      "stock": 10,
      "type": "item"
    },
    {
      "deleted": false,
      "iid": "iid:1",
      "price": 3,
      "sku": "B1",
      "stock": 10,
      "type": "item"
    }
  ],
  "last": [
    {
      "deleted": false,
      "iid": "iid:9999",
      "price": 3,
      "sku": "B9999",
      "stock": 10,
      "type": "item"
    }
  ]
}
```

## Insert an item

Insert item `M1` with price 3 and stock 5 and retain its typed IID for the later lookup and deletion.

### Typescript

<!-- walkthrough:insert:call:typescript -->
```typescript
const made = await db.write(Item.insert({ sku: "M1", price: 3n, stock: 5n }));
```

### Rust

<!-- walkthrough:insert:call:rust -->
```rust
let made: Vec<Item> = db.write(Item::insert("M1").price(3).stock(5)).await?;
```

### C

<!-- walkthrough:insert:call:c -->
```c
tb_walkthrough_item_values_t values = {
    .sku = "M1", .price = 3, .has_price = true, .stock = 5, .has_stock = true};
tb_step_t step;
OK(tb_walkthrough_item_insert(p, &values, &step, NULL));
OK(type_bridge_database_write(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &made,
                              &diagnostics));
```

### Plan

<!-- walkthrough:insert:plan -->
```json
[
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "price",
        "value_type": "long"
      },
      {
        "id": 1,
        "optional": false,
        "public_name": "sku",
        "value_type": "string"
      },
      {
        "id": 2,
        "optional": false,
        "public_name": "stock",
        "value_type": "long"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "insert",
        "things": [
          {
            "binding": 0,
            "fields": [
              [
                {
                  "attribute": "price",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 0,
                  "kind": "input"
                }
              ],
              [
                {
                  "attribute": "sku",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 1,
                  "kind": "input"
                }
              ],
              [
                {
                  "attribute": "stock",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 2,
                  "kind": "input"
                }
              ]
            ],
            "players": [],
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.output.rows",
      "query.plan",
      "query.plan.v3",
      "query.write.insert"
    ]
  }
]
```

### TypeQL

<!-- walkthrough:insert:typeql -->
```typeql
given $price: integer, $sku: string, $stock: integer; insert $item isa item, has price == $price, has sku == $sku, has stock == $stock; fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};
```

### Typed result

<!-- walkthrough:insert:models -->
```json
[
  {
    "deleted": false,
    "iid": "iid:0",
    "price": 3,
    "sku": "M1",
    "stock": 5,
    "type": "item"
  }
]
```

## Put by key

Put item `M1` by its key alone, then set its price and stock in the same
transaction: the stock changes from 5 to 6 and the IID stays. Fields supplied
to a `put` take part in its match. The answer is the set's.

### Typescript

<!-- walkthrough:put:call:typescript -->
```typescript
const [items] = await db.write(tx => {
  tx.stage(Item.put({ sku: "M1" }));
  return [tx.stage(Item.get("M1").set({ price: 3n, stock: 6n }))];
});
```

### Rust

<!-- walkthrough:put:call:rust -->
```rust
let mut tx = db.write_transaction().await?;
tx.stage(Item::put("M1"))?;
let updated = tx.stage(Item::get("M1").set(Item::PRICE, 3).set(Item::STOCK, 6))?;
tx.commit().await?;
let items: Vec<Item> = updated.result()?;
```

### C

<!-- walkthrough:put:call:c -->
```c
tb_walkthrough_item_values_t key = {.sku = "M1"};
tb_walkthrough_item_handle_t item;
tb_step_t put, update;
OK(tb_walkthrough_item_put(p, &key, &put, NULL));
OK(tb_walkthrough_item_get(p, "M1", &item));
tb_walkthrough_item_set_t values = {.price = tb_integer_64(3), .stock = tb_integer_64(6)};
OK(tb_walkthrough_item_set(p, item, &values, &update));
OK(type_bridge_database_transaction(database, TYPE_BRIDGE_TRANSACTION_WRITE, &tx,
                                    &diagnostics));
OK(type_bridge_staged_transaction_stage_step(tx, p, &put, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                             &staged[0], &diagnostics));
OK(type_bridge_staged_transaction_stage_step(tx, p, &update, 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                             &staged[1], &diagnostics));
OK(type_bridge_staged_transaction_commit(tx, &diagnostics));
OK(type_bridge_staged_step_rows(staged[1], &items, &diagnostics));
```

### Plan

<!-- walkthrough:put:plan -->
```json
[
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "sku",
        "value_type": "string"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "put",
        "things": [
          {
            "binding": 0,
            "fields": [
              [
                {
                  "attribute": "sku",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 0,
                  "kind": "input"
                }
              ]
            ],
            "players": [],
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.output.rows",
      "query.plan",
      "query.plan.v3",
      "query.write.put"
    ]
  },
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      },
      {
        "id": 1,
        "variable": "item_sku"
      },
      {
        "id": 2,
        "variable": "item_price"
      },
      {
        "id": 3,
        "variable": "item_stock"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "price",
        "value_type": "long"
      },
      {
        "id": 1,
        "optional": false,
        "public_name": "stock",
        "value_type": "long"
      },
      {
        "id": 2,
        "optional": false,
        "public_name": "sku",
        "value_type": "string"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "match",
        "patterns": [
          {
            "binding": 0,
            "include_subtypes": true,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          },
          {
            "attribute": 1,
            "attribute_id": "sku",
            "kind": "has",
            "owner": 0
          },
          {
            "binding": 2,
            "expr": {
              "kind": "operand",
              "value": {
                "column": 0,
                "kind": "input"
              }
            },
            "kind": "let"
          },
          {
            "binding": 3,
            "expr": {
              "kind": "operand",
              "value": {
                "column": 1,
                "kind": "input"
              }
            },
            "kind": "let"
          },
          {
            "comparator": "equal",
            "kind": "value",
            "left": {
              "binding": 1,
              "kind": "binding"
            },
            "right": {
              "column": 2,
              "kind": "input"
            }
          }
        ]
      },
      {
        "kind": "update",
        "sets": [
          {
            "field": {
              "attribute": "price",
              "owner": {
                "kind": "entity",
                "label": "item"
              }
            },
            "kind": "field",
            "operand": {
              "binding": 2,
              "kind": "binding"
            },
            "owner": 0
          },
          {
            "field": {
              "attribute": "stock",
              "owner": {
                "kind": "entity",
                "label": "item"
              }
            },
            "kind": "field",
            "operand": {
              "binding": 3,
              "kind": "binding"
            },
            "owner": 0
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.let",
      "query.output.rows",
      "query.pattern.has",
      "query.pattern.isa",
      "query.pattern.isa-subtypes",
      "query.pattern.value",
      "query.plan",
      "query.plan.v3",
      "query.write.update"
    ]
  }
]
```

### TypeQL

<!-- walkthrough:put:typeql -->
```typeql
given $sku: string; put $item isa! item, has sku == $sku; fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};

given $price: integer, $stock: integer, $sku: string; match $item isa item; $item has sku $item_sku; $item_sku == $sku; let $item_price = $price; let $item_stock = $stock; update $item has price == $item_price; $item has stock == $item_stock; fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};
```

### Typed result

<!-- walkthrough:put:models -->
```json
[
  {
    "deleted": false,
    "iid": "iid:0",
    "price": 3,
    "sku": "M1",
    "stock": 6,
    "type": "item"
  }
]
```

## Filter by typed IID

Read the inserted item by its typed IID, which the plan carries in its match. The returned model has stock 6.

### Typescript

<!-- walkthrough:typed_iid:call:typescript -->
```typescript
const items = await db.read(Item.where(Item.iid.eq(iid)));
```

### Rust

<!-- walkthrough:typed_iid:call:rust -->
```rust
let items: Vec<Item> = db.read(Item::all().where_iid(iid)).await?;
```

### C

<!-- walkthrough:typed_iid:call:c -->
```c
tb_walkthrough_item_handle_t item;
tb_step_t step;
OK(tb_walkthrough_item_all(p, &item));
OK(tb_walkthrough_item_where(p, &item, type_bridge_plan_step_iid_in(p, item.binding, &iid, 1)));
OK(tb_walkthrough_item_rows(p, item, &step));
OK(type_bridge_database_read(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &items,
                             &diagnostics));
```

### Plan

<!-- walkthrough:typed_iid:plan -->
```json
[
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "rows"
    },
    "output": {
      "columns": [
        0
      ],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "match",
        "patterns": [
          {
            "binding": 0,
            "include_subtypes": true,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          },
          {
            "binding": 0,
            "iid": "0x1e00020000000000002711",
            "kind": "iid"
          }
        ]
      },
      {
        "kind": "limit",
        "rows": 100001
      }
    ],
    "required_capabilities": [
      "query.output.rows",
      "query.pattern.iid",
      "query.pattern.isa",
      "query.pattern.isa-subtypes",
      "query.plan",
      "query.plan.v3",
      "query.stage.limit"
    ]
  },
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "match",
        "patterns": [
          {
            "binding": 0,
            "include_subtypes": false,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.output.rows",
      "query.pattern.isa",
      "query.plan",
      "query.plan.v3"
    ]
  }
]
```

### TypeQL

<!-- walkthrough:typed_iid:typeql -->
```typeql
match $item isa item; $item iid 0x1e00020000000000002711; limit 100001; select $item;

{hydration_iids}
match $item isa! item; fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};
```

### Typed result

<!-- walkthrough:typed_iid:models -->
```json
[
  {
    "deleted": false,
    "iid": "iid:0",
    "price": 3,
    "sku": "M1",
    "stock": 6,
    "type": "item"
  }
]
```

## Filtered typed read with fetch

Filter items by `sku` equal to `M1`. The read hydrates the complete generated item model.

### Typescript

<!-- walkthrough:filtered_fetch:call:typescript -->
```typescript
const items = await db.read(Item.where(Item.sku.eq("M1")));
```

### Rust

<!-- walkthrough:filtered_fetch:call:rust -->
```rust
let items: Vec<Item> = db.read(Item::where_(Item::SKU.eq("M1"))).await?;
```

### C

<!-- walkthrough:filtered_fetch:call:c -->
```c
tb_walkthrough_item_handle_t item;
tb_step_t step;
OK(tb_walkthrough_item_all(p, &item));
OK(tb_walkthrough_item_where(
    p, &item, tb_string_eq(tb_walkthrough_item_plan_sku(p, item), tb_string(text("M1")))));
OK(tb_walkthrough_item_rows(p, item, &step));
OK(type_bridge_database_read(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &items,
                             &diagnostics));
```

### Plan

<!-- walkthrough:filtered_fetch:plan -->
```json
[
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      },
      {
        "id": 1,
        "variable": "item_sku"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "sku",
        "value_type": "string"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "rows"
    },
    "output": {
      "columns": [
        0
      ],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "match",
        "patterns": [
          {
            "binding": 0,
            "include_subtypes": true,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          },
          {
            "attribute": 1,
            "attribute_id": "sku",
            "kind": "has",
            "owner": 0
          },
          {
            "comparator": "equal",
            "kind": "value",
            "left": {
              "binding": 1,
              "kind": "binding"
            },
            "right": {
              "column": 0,
              "kind": "input"
            }
          }
        ]
      },
      {
        "kind": "limit",
        "rows": 100001
      }
    ],
    "required_capabilities": [
      "query.input.columns",
      "query.input.given-rows",
      "query.output.rows",
      "query.pattern.has",
      "query.pattern.isa",
      "query.pattern.isa-subtypes",
      "query.pattern.value",
      "query.plan",
      "query.plan.v3",
      "query.stage.limit"
    ]
  },
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      },
      {
        "id": 1,
        "variable": "item_sku"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "match",
        "patterns": [
          {
            "binding": 0,
            "include_subtypes": false,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.output.rows",
      "query.pattern.isa",
      "query.plan",
      "query.plan.v3"
    ]
  }
]
```

### TypeQL

<!-- walkthrough:filtered_fetch:typeql -->
```typeql
given $sku: string; match $item isa item; $item has sku $item_sku; $item_sku == $sku; limit 100001; select $item;

{hydration_iids}
match $item isa! item; fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};
```

### Typed result

<!-- walkthrough:filtered_fetch:models -->
```json
[
  {
    "deleted": false,
    "iid": "iid:0",
    "price": 3,
    "sku": "M1",
    "stock": 6,
    "type": "item"
  }
]
```

## Update by IID

Update the selected item to price 3 and stock 8, retaining its key and identity. The return value is hydrated after the write.

### Typescript

<!-- walkthrough:update:call:typescript -->
```typescript
const updated = await db.write(Item.where(Item.iid.eq(iid)).set({ price: 3n, stock: 8n }));
```

### Rust

<!-- walkthrough:update:call:rust -->
```rust
let item = Item::all().where_iid(iid);
let updated: Vec<Item> = db.write(item.set(Item::PRICE, 3).set(Item::STOCK, 8)).await?;
```

### C

<!-- walkthrough:update:call:c -->
```c
tb_walkthrough_item_handle_t item;
tb_step_t step;
OK(tb_walkthrough_item_all(p, &item));
OK(tb_walkthrough_item_where(p, &item, type_bridge_plan_step_iid_in(p, item.binding, &iid, 1)));
tb_walkthrough_item_set_t values = {.price = tb_integer_64(3), .stock = tb_integer_64(8)};
OK(tb_walkthrough_item_set(p, item, &values, &step));
OK(type_bridge_database_write(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &updated,
                              &diagnostics));
```

### Plan

<!-- walkthrough:update:plan -->
```json
[
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      },
      {
        "id": 1,
        "variable": "item_price"
      },
      {
        "id": 2,
        "variable": "item_stock"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "price",
        "value_type": "long"
      },
      {
        "id": 1,
        "optional": false,
        "public_name": "stock",
        "value_type": "long"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "match",
        "patterns": [
          {
            "binding": 0,
            "include_subtypes": true,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          },
          {
            "binding": 0,
            "iid": "0x1e00020000000000002711",
            "kind": "iid"
          },
          {
            "binding": 1,
            "expr": {
              "kind": "operand",
              "value": {
                "column": 0,
                "kind": "input"
              }
            },
            "kind": "let"
          },
          {
            "binding": 2,
            "expr": {
              "kind": "operand",
              "value": {
                "column": 1,
                "kind": "input"
              }
            },
            "kind": "let"
          }
        ]
      },
      {
        "kind": "update",
        "sets": [
          {
            "field": {
              "attribute": "price",
              "owner": {
                "kind": "entity",
                "label": "item"
              }
            },
            "kind": "field",
            "operand": {
              "binding": 1,
              "kind": "binding"
            },
            "owner": 0
          },
          {
            "field": {
              "attribute": "stock",
              "owner": {
                "kind": "entity",
                "label": "item"
              }
            },
            "kind": "field",
            "operand": {
              "binding": 2,
              "kind": "binding"
            },
            "owner": 0
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.let",
      "query.output.rows",
      "query.pattern.iid",
      "query.pattern.isa",
      "query.pattern.isa-subtypes",
      "query.plan",
      "query.plan.v3",
      "query.write.update"
    ]
  }
]
```

### TypeQL

<!-- walkthrough:update:typeql -->
```typeql
given $price: integer, $stock: integer; match $item isa item; $item iid 0x1e00020000000000002711; let $item_price = $price; let $item_stock = $stock; update $item has price == $item_price; $item has stock == $item_stock; fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};
```

### Typed result

<!-- walkthrough:update:models -->
```json
[
  {
    "deleted": false,
    "iid": "iid:0",
    "price": 3,
    "sku": "M1",
    "stock": 8,
    "type": "item"
  }
]
```

## Insert related rows

Insert order lines `L1` and `L2` as one list insert. Each row names its players by key, account `A1` and item `I1`; rows that differ only in their literals are one statement.

### Typescript

<!-- walkthrough:insert_many:call:typescript -->
```typescript
const lines = await db.write(OrderLine.insert(["L1", "L2"].map(key => (
  { orderId: key, quantity: 1n, buyer: Account.get("A1"), item: Item.get("I1") }
))));
```

### Rust

<!-- walkthrough:insert_many:call:rust -->
```rust
let lines: Vec<OrderLine> = db
    .write(OrderLine::insert_many(["L1", "L2"].map(|key| {
        OrderLine::insert().order_id(key).quantity(1).buyer(&Account::get("A1")).item(&Item::get("I1"))
    })))
    .await?;
```

### C

<!-- walkthrough:insert_many:call:c -->
```c
const char *keys[2] = {"L1", "L2"};
tb_walkthrough_order_line_values_t values[2];
for (size_t n = 0; n < 2; ++n) {
  tb_walkthrough_account_handle_t buyer;
  tb_walkthrough_item_handle_t item;
  OK(tb_walkthrough_account_get(p, "A1", &buyer));
  OK(tb_walkthrough_item_get(p, "I1", &item));
  values[n] = (tb_walkthrough_order_line_values_t){
      .order_id = keys[n], .has_order_id = true, .quantity = 1, .has_quantity = true,
      .buyer = buyer, .item = item};
}
tb_step_t step;
OK(tb_walkthrough_order_line_insert_many(p, values, 2, &step));
OK(type_bridge_database_write(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &lines,
                              &diagnostics));
```

### Plan

<!-- walkthrough:insert_many:plan -->
```json
[
  {
    "bindings": [
      {
        "id": 0,
        "variable": "account"
      },
      {
        "id": 1,
        "variable": "account_account_id"
      },
      {
        "id": 2,
        "variable": "item"
      },
      {
        "id": 3,
        "variable": "item_sku"
      },
      {
        "id": 4,
        "variable": "account_order_id"
      },
      {
        "id": 5,
        "variable": "account_quantity"
      },
      {
        "id": 6,
        "variable": "order_line"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "order_id",
        "value_type": "string"
      },
      {
        "id": 1,
        "optional": false,
        "public_name": "quantity",
        "value_type": "long"
      },
      {
        "id": 2,
        "optional": false,
        "public_name": "account_id",
        "value_type": "string"
      },
      {
        "id": 3,
        "optional": false,
        "public_name": "sku",
        "value_type": "string"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "match",
        "patterns": [
          {
            "binding": 0,
            "include_subtypes": true,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "account"
            }
          },
          {
            "binding": 2,
            "include_subtypes": true,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          },
          {
            "attribute": 1,
            "attribute_id": "account-id",
            "kind": "has",
            "owner": 0
          },
          {
            "attribute": 3,
            "attribute_id": "sku",
            "kind": "has",
            "owner": 2
          },
          {
            "binding": 4,
            "expr": {
              "kind": "operand",
              "value": {
                "column": 0,
                "kind": "input"
              }
            },
            "kind": "let"
          },
          {
            "binding": 5,
            "expr": {
              "kind": "operand",
              "value": {
                "column": 1,
                "kind": "input"
              }
            },
            "kind": "let"
          },
          {
            "comparator": "equal",
            "kind": "value",
            "left": {
              "binding": 1,
              "kind": "binding"
            },
            "right": {
              "column": 2,
              "kind": "input"
            }
          },
          {
            "comparator": "equal",
            "kind": "value",
            "left": {
              "binding": 3,
              "kind": "binding"
            },
            "right": {
              "column": 3,
              "kind": "input"
            }
          }
        ]
      },
      {
        "kind": "insert",
        "things": [
          {
            "binding": 6,
            "fields": [
              [
                {
                  "attribute": "order-id",
                  "owner": {
                    "kind": "relation",
                    "label": "order-line"
                  }
                },
                {
                  "binding": 4,
                  "kind": "binding"
                }
              ],
              [
                {
                  "attribute": "quantity",
                  "owner": {
                    "kind": "relation",
                    "label": "order-line"
                  }
                },
                {
                  "binding": 5,
                  "kind": "binding"
                }
              ]
            ],
            "players": [
              [
                {
                  "declaring_relation": "order-line",
                  "label": "buyer"
                },
                0
              ],
              [
                {
                  "declaring_relation": "order-line",
                  "label": "item"
                },
                2
              ]
            ],
            "type_id": {
              "kind": "relation",
              "label": "order-line"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [
          {
            "required": false,
            "role": {
              "declaring_relation": "order-line",
              "label": "buyer"
            }
          },
          {
            "required": false,
            "role": {
              "declaring_relation": "order-line",
              "label": "item"
            }
          }
        ],
        "thing": 6
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.let",
      "query.output.rows",
      "query.pattern.has",
      "query.pattern.isa",
      "query.pattern.isa-subtypes",
      "query.pattern.value",
      "query.plan",
      "query.plan.v3",
      "query.write.insert"
    ]
  }
]
```

### TypeQL

<!-- walkthrough:insert_many:typeql -->
```typeql
given $order_id: string, $quantity: integer, $account_id: string, $sku: string; match $account isa account; $item isa item; $account has account-id $account_account_id; $item has sku $item_sku; $account_account_id == $account_id; $item_sku == $sku; let $account_order_id = $order_id; let $account_quantity = $quantity; insert $order_line isa order-line, links (buyer: $account, item: $item), has order-id == $account_order_id, has quantity == $account_quantity; match try { $order_line links (buyer: $PlanFetchRole0); 
 $PlanFetchRole0 isa! $PlanFetchRole0Type; 
 let $PlanFetchRole0Iid = iid($PlanFetchRole0); 
 let $PlanFetchRole0Label = label($PlanFetchRole0Type); 
}; try { $order_line links (item: $PlanFetchRole1); 
 $PlanFetchRole1 isa! $PlanFetchRole1Type; 
 let $PlanFetchRole1Iid = iid($PlanFetchRole1); 
 let $PlanFetchRole1Label = label($PlanFetchRole1Type); 
}; fetch { "_iid": iid($order_line), "_type": ( match $order_line isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $order_line.*}, "_role_0_iid": $PlanFetchRole0Iid?, "_role_0_type": $PlanFetchRole0Label?, "_role_0_attributes": {  $PlanFetchRole0?.*}, "_role_1_iid": $PlanFetchRole1Iid?, "_role_1_type": $PlanFetchRole1Label?, "_role_1_attributes": {  $PlanFetchRole1?.*}};
```

### Typed result

<!-- walkthrough:insert_many:models -->
```json
[
  {
    "buyer": {
      "iid": "iid:0",
      "type": "account"
    },
    "deleted": false,
    "iid": "iid:1",
    "item": {
      "iid": "iid:2",
      "type": "item"
    },
    "order_id": "L1",
    "quantity": 1,
    "type": "order-line"
  },
  {
    "buyer": {
      "iid": "iid:0",
      "type": "account"
    },
    "deleted": false,
    "iid": "iid:3",
    "item": {
      "iid": "iid:2",
      "type": "item"
    },
    "order_id": "L2",
    "quantity": 1,
    "type": "order-line"
  }
]
```

## Delete and read the snapshot

Delete item `M1` by its typed IID and return its last values, including stock 8. The returned model is marked deleted.

### Typescript

<!-- walkthrough:delete_returning:call:typescript -->
```typescript
const deleted = await db.write(Item.where(Item.iid.eq(iid)).delete());
```

### Rust

<!-- walkthrough:delete_returning:call:rust -->
```rust
let deleted: Vec<Item> = db.write(Item::all().where_iid(iid).delete()).await?;
```

### C

<!-- walkthrough:delete_returning:call:c -->
```c
tb_walkthrough_item_handle_t item;
tb_step_t step;
OK(tb_walkthrough_item_all(p, &item));
OK(tb_walkthrough_item_where(p, &item, type_bridge_plan_step_iid_in(p, item.binding, &iid, 1)));
OK(tb_walkthrough_item_delete(p, item, &step));
OK(type_bridge_database_write(database, p, &step, 1, TYPE_BRIDGE_PLAN_STEP_ROWS, &deleted,
                              &diagnostics));
```

### Plan

<!-- walkthrough:delete_returning:plan -->
```json
[
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "match",
        "patterns": [
          {
            "binding": 0,
            "include_subtypes": true,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          },
          {
            "binding": 0,
            "iid": "0x1e00020000000000002711",
            "kind": "iid"
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      },
      {
        "items": [
          {
            "binding": 0,
            "kind": "thing"
          }
        ],
        "kind": "delete"
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.output.rows",
      "query.pattern.iid",
      "query.pattern.isa",
      "query.pattern.isa-subtypes",
      "query.plan",
      "query.plan.v3",
      "query.write.delete",
      "query.write.delete-snapshot"
    ]
  }
]
```

### TypeQL

<!-- walkthrough:delete_returning:typeql -->
```typeql
given $delete_snapshot_iid0: string; match $item isa item; let $delete_snapshot_iid1 = iid($item); $delete_snapshot_iid1 == $delete_snapshot_iid0; fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};

given $delete_snapshot_iid0: string; match $item isa item; let $delete_snapshot_iid1 = iid($item); $delete_snapshot_iid1 == $delete_snapshot_iid0; delete $item;
```

### Typed result

<!-- walkthrough:delete_returning:models -->
```json
[
  {
    "deleted": true,
    "iid": "iid:0",
    "price": 3,
    "sku": "M1",
    "stock": 8,
    "type": "item"
  }
]
```

## One transaction with dependent plans

Stage a new account `A2`, a new item `I2`, and order line `O2` in one transaction. The third statement matches the keys inserted by the first two, so those players are visible before commit. The programs assert the order line points to the new account and item.

### Typescript

<!-- walkthrough:staged_transaction:call:typescript -->
```typescript
const [account, item, order] = await db.write(tx => [
  tx.stage(Account.insert({ accountId: "A2", balance: 20n })),
  tx.stage(Item.insert({ sku: "I2", price: 4n, stock: 3n })),
  tx.stage(OrderLine.insert({
    orderId: "O2", quantity: 1n, buyer: Account.get("A2"), item: Item.get("I2"),
  })),
]);
const answers = [...account, ...item, ...order];
```

### Rust

<!-- walkthrough:staged_transaction:call:rust -->
```rust
let mut tx = db.write_transaction().await?;
let account = tx.stage(Account::insert("A2").balance(20))?;
let item = tx.stage(Item::insert("I2").price(4).stock(3))?;
let order = tx.stage(OrderLine::insert().order_id("O2").quantity(1)
    .buyer(&Account::get("A2")).item(&Item::get("I2")))?;
tx.commit().await?;
let (accounts, items, orders) = (account.result()?, item.result()?, order.result()?);
```

### C

<!-- walkthrough:staged_transaction:call:c -->
```c
tb_walkthrough_account_values_t account = {
    .account_id = "A2", .balance = 20, .has_balance = true};
tb_walkthrough_item_values_t item = {
    .sku = "I2", .price = 4, .has_price = true, .stock = 3, .has_stock = true};
tb_walkthrough_account_handle_t buyer;
tb_walkthrough_item_handle_t bought;
tb_step_t steps[3];
OK(tb_walkthrough_account_insert(p, &account, &steps[0], NULL));
OK(tb_walkthrough_item_insert(p, &item, &steps[1], NULL));
OK(tb_walkthrough_account_get(p, "A2", &buyer));
OK(tb_walkthrough_item_get(p, "I2", &bought));
tb_walkthrough_order_line_values_t order = {.order_id = "O2", .has_order_id = true,
                                            .quantity = 1, .has_quantity = true,
                                            .buyer = buyer, .item = bought};
OK(tb_walkthrough_order_line_insert(p, &order, &steps[2], NULL));
OK(type_bridge_database_transaction(database, TYPE_BRIDGE_TRANSACTION_WRITE, &tx,
                                    &diagnostics));
for (size_t i = 0; i < 3; ++i)
  OK(type_bridge_staged_transaction_stage_step(tx, p, &steps[i], 1, TYPE_BRIDGE_PLAN_STEP_ROWS,
                                               &staged[i], &diagnostics));
OK(type_bridge_staged_transaction_commit(tx, &diagnostics));
for (size_t i = 0; i < 3; ++i)
  OK(type_bridge_staged_step_rows(staged[i], &answers[i], &diagnostics));
```

### Plan

<!-- walkthrough:staged_transaction:plan -->
```json
[
  {
    "bindings": [
      {
        "id": 0,
        "variable": "account"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "account_id",
        "value_type": "string"
      },
      {
        "id": 1,
        "optional": false,
        "public_name": "balance",
        "value_type": "long"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "insert",
        "things": [
          {
            "binding": 0,
            "fields": [
              [
                {
                  "attribute": "account-id",
                  "owner": {
                    "kind": "entity",
                    "label": "account"
                  }
                },
                {
                  "column": 0,
                  "kind": "input"
                }
              ],
              [
                {
                  "attribute": "balance",
                  "owner": {
                    "kind": "entity",
                    "label": "account"
                  }
                },
                {
                  "column": 1,
                  "kind": "input"
                }
              ]
            ],
            "players": [],
            "type_id": {
              "kind": "entity",
              "label": "account"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.output.rows",
      "query.plan",
      "query.plan.v3",
      "query.write.insert"
    ]
  },
  {
    "bindings": [
      {
        "id": 0,
        "variable": "item"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "price",
        "value_type": "long"
      },
      {
        "id": 1,
        "optional": false,
        "public_name": "sku",
        "value_type": "string"
      },
      {
        "id": 2,
        "optional": false,
        "public_name": "stock",
        "value_type": "long"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "insert",
        "things": [
          {
            "binding": 0,
            "fields": [
              [
                {
                  "attribute": "price",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 0,
                  "kind": "input"
                }
              ],
              [
                {
                  "attribute": "sku",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 1,
                  "kind": "input"
                }
              ],
              [
                {
                  "attribute": "stock",
                  "owner": {
                    "kind": "entity",
                    "label": "item"
                  }
                },
                {
                  "column": 2,
                  "kind": "input"
                }
              ]
            ],
            "players": [],
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [],
        "thing": 0
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.output.rows",
      "query.plan",
      "query.plan.v3",
      "query.write.insert"
    ]
  },
  {
    "bindings": [
      {
        "id": 0,
        "variable": "account"
      },
      {
        "id": 1,
        "variable": "account_account_id"
      },
      {
        "id": 2,
        "variable": "item"
      },
      {
        "id": 3,
        "variable": "item_sku"
      },
      {
        "id": 4,
        "variable": "account_order_id"
      },
      {
        "id": 5,
        "variable": "account_quantity"
      },
      {
        "id": 6,
        "variable": "order_line"
      }
    ],
    "format": "typebridge.query-plan/v3",
    "functions": [],
    "inputs": [
      {
        "id": 0,
        "optional": false,
        "public_name": "order_id",
        "value_type": "string"
      },
      {
        "id": 1,
        "optional": false,
        "public_name": "quantity",
        "value_type": "long"
      },
      {
        "id": 2,
        "optional": false,
        "public_name": "account_id",
        "value_type": "string"
      },
      {
        "id": 3,
        "optional": false,
        "public_name": "sku",
        "value_type": "string"
      }
    ],
    "managed_semantics": {
      "algorithm": "sha256",
      "canonicalization": "typebridge.managed-semantic/v1",
      "digest": "2570099d0a370ee35940a05381b04bf7174ad4d7b8a212718b9ec4536146e342",
      "domain": "typebridge.schema.managed-semantic",
      "semantic_profile": "typedb-3.13.6/v1"
    },
    "operation": {
      "kind": "write",
      "returns": "rows"
    },
    "output": {
      "columns": [],
      "kind": "rows"
    },
    "pipeline": [
      {
        "kind": "match",
        "patterns": [
          {
            "binding": 0,
            "include_subtypes": true,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "account"
            }
          },
          {
            "binding": 2,
            "include_subtypes": true,
            "kind": "isa",
            "type_id": {
              "kind": "entity",
              "label": "item"
            }
          },
          {
            "attribute": 1,
            "attribute_id": "account-id",
            "kind": "has",
            "owner": 0
          },
          {
            "attribute": 3,
            "attribute_id": "sku",
            "kind": "has",
            "owner": 2
          },
          {
            "binding": 4,
            "expr": {
              "kind": "operand",
              "value": {
                "column": 0,
                "kind": "input"
              }
            },
            "kind": "let"
          },
          {
            "binding": 5,
            "expr": {
              "kind": "operand",
              "value": {
                "column": 1,
                "kind": "input"
              }
            },
            "kind": "let"
          },
          {
            "comparator": "equal",
            "kind": "value",
            "left": {
              "binding": 1,
              "kind": "binding"
            },
            "right": {
              "column": 2,
              "kind": "input"
            }
          },
          {
            "comparator": "equal",
            "kind": "value",
            "left": {
              "binding": 3,
              "kind": "binding"
            },
            "right": {
              "column": 3,
              "kind": "input"
            }
          }
        ]
      },
      {
        "kind": "insert",
        "things": [
          {
            "binding": 6,
            "fields": [
              [
                {
                  "attribute": "order-id",
                  "owner": {
                    "kind": "relation",
                    "label": "order-line"
                  }
                },
                {
                  "binding": 4,
                  "kind": "binding"
                }
              ],
              [
                {
                  "attribute": "quantity",
                  "owner": {
                    "kind": "relation",
                    "label": "order-line"
                  }
                },
                {
                  "binding": 5,
                  "kind": "binding"
                }
              ]
            ],
            "players": [
              [
                {
                  "declaring_relation": "order-line",
                  "label": "buyer"
                },
                0
              ],
              [
                {
                  "declaring_relation": "order-line",
                  "label": "item"
                },
                2
              ]
            ],
            "type_id": {
              "kind": "relation",
              "label": "order-line"
            }
          }
        ]
      },
      {
        "kind": "fetch",
        "roles": [
          {
            "required": false,
            "role": {
              "declaring_relation": "order-line",
              "label": "buyer"
            }
          },
          {
            "required": false,
            "role": {
              "declaring_relation": "order-line",
              "label": "item"
            }
          }
        ],
        "thing": 6
      }
    ],
    "required_capabilities": [
      "query.fetch.thing",
      "query.input.columns",
      "query.input.given-rows",
      "query.let",
      "query.output.rows",
      "query.pattern.has",
      "query.pattern.isa",
      "query.pattern.isa-subtypes",
      "query.pattern.value",
      "query.plan",
      "query.plan.v3",
      "query.write.insert"
    ]
  }
]
```

### TypeQL

<!-- walkthrough:staged_transaction:typeql -->
```typeql
given $account_id: string, $balance: integer; insert $account isa account, has account-id == $account_id, has balance == $balance; fetch { "_iid": iid($account), "_type": ( match $account isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $account.*}};

given $price: integer, $sku: string, $stock: integer; insert $item isa item, has price == $price, has sku == $sku, has stock == $stock; fetch { "_iid": iid($item), "_type": ( match $item isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $item.*}};

given $order_id: string, $quantity: integer, $account_id: string, $sku: string; match $account isa account; $item isa item; $account has account-id $account_account_id; $item has sku $item_sku; $account_account_id == $account_id; $item_sku == $sku; let $account_order_id = $order_id; let $account_quantity = $quantity; insert $order_line isa order-line, links (buyer: $account, item: $item), has order-id == $account_order_id, has quantity == $account_quantity; match try { $order_line links (buyer: $PlanFetchRole0); 
 $PlanFetchRole0 isa! $PlanFetchRole0Type; 
 let $PlanFetchRole0Iid = iid($PlanFetchRole0); 
 let $PlanFetchRole0Label = label($PlanFetchRole0Type); 
}; try { $order_line links (item: $PlanFetchRole1); 
 $PlanFetchRole1 isa! $PlanFetchRole1Type; 
 let $PlanFetchRole1Iid = iid($PlanFetchRole1); 
 let $PlanFetchRole1Label = label($PlanFetchRole1Type); 
}; fetch { "_iid": iid($order_line), "_type": ( match $order_line isa! $PlanFetchType; let $PlanFetchLabel = label($PlanFetchType); return first $PlanFetchLabel; ), "attributes": {  $order_line.*}, "_role_0_iid": $PlanFetchRole0Iid?, "_role_0_type": $PlanFetchRole0Label?, "_role_0_attributes": {  $PlanFetchRole0?.*}, "_role_1_iid": $PlanFetchRole1Iid?, "_role_1_type": $PlanFetchRole1Label?, "_role_1_attributes": {  $PlanFetchRole1?.*}};
```

### Typed result

<!-- walkthrough:staged_transaction:models -->
```json
[
  {
    "account_id": "A2",
    "balance": 20,
    "deleted": false,
    "iid": "iid:0",
    "type": "account"
  },
  {
    "deleted": false,
    "iid": "iid:1",
    "price": 4,
    "sku": "I2",
    "stock": 3,
    "type": "item"
  },
  {
    "buyer": {
      "iid": "iid:0",
      "type": "account"
    },
    "deleted": false,
    "iid": "iid:2",
    "item": {
      "iid": "iid:1",
      "type": "item"
    },
    "order_id": "O2",
    "quantity": 1,
    "type": "order-line"
  }
]
```

## Unchecked raw query

Count the four order lines with raw `execute_query` in a raw read transaction. This call has no typed plan and no generated-model hydration. Its result is explicitly labelled unchecked in the transcript.

### Typescript

<!-- walkthrough:raw_unchecked:call:typescript -->
```typescript
const tx = await db.rawTransaction("read");
try {
  const answer = await tx.executeQuery("match $x isa order-line; reduce $n = count;");
} finally {
  await tx.close();
}
```

### Rust

<!-- walkthrough:raw_unchecked:call:rust -->
```rust
let mut tx = db.raw_transaction(TransactionKind::Read).await?;
let answer = tx.execute_query("match $x isa order-line; reduce $n = count;").await?;
```

### C

<!-- walkthrough:raw_unchecked:call:c -->
```c
OK(type_bridge_database_raw_transaction(database, TYPE_BRIDGE_TRANSACTION_READ, &tx,
                                        &errors));
OK(type_bridge_raw_transaction_execute_query(
    tx, text("match $x isa order-line; reduce $n = count;"), &answer, &errors));
```

### Raw answer

<!-- walkthrough:raw_unchecked:raw -->
```json
{
  "answerType": "conceptRows",
  "answers": [
    {
      "data": {
        "n": {
          "kind": "value",
          "value": 4,
          "valueType": "integer"
        }
      },
      "involvedBlocks": null
    }
  ],
  "query": null,
  "queryType": "read",
  "warning": null
}
```
