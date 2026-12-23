//! Finite grammar. Each write, nonliteral operand, pin, filter, window and
//! explicit result costs one. Up to three ordinary writes and one final
//! clear/unlink; a put or an unlink ends the writes. A deleted variable
//! leaves scope. Named witnesses are free.
use Op::*;
use Read::*;

#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Read {
    Literal,
    Own,
    Other,
    Multi,
    Both,
    Increment,
    Decrement,
}
#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    Set(Read),
    Insert(Read),
    Put(Read),
    PutExact(Read),
    Delete,
    Link,
    Clear,
    Unlink,
    Charge,
    Purchase,
    PutSale,
    /// Put sale 0 again: ticket 0, with the buyer and the item as players.
    PutSeededSale,
    /// Read a field of the separately keyed item 2.
    CopyStockToPrice,
    CopyIdToPrice,
    ConditionalPrice,
    SetBuyerBalance,
    /// Set the buyer's balance to the item stock the first write read,
    /// with the same `Value`.
    BalanceFromReadStock,
    StockFromAbstractBalance,
    StockWithEitherGuard,
    StockWithNegatedGuard,
    IncrementBuyerStock {
        require_stock: bool,
    },
    CopyBuyerStock,
    CopyStockToBalance,
    /// Take the item off the row's sale's goods.
    DropGoods,
    /// Insert a sale for buyer 1 with the item as goods, its ticket the
    /// row's sale's plus 10.
    Reorder,
}
#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pin {
    All,
    Key,
    Iid,
    NonKey,
    Missing,
    /// Only things with stock above zero: a condition of the thing, not a
    /// key.
    Stocked,
}
#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Window {
    None,
    Before,
    After,
    Between,
    AfterInput,
    LimitAfterSortBeforeWrite,
    BuyerStock,
    Price,
}
#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum End {
    OptionalModel,
    /// The buyers with an optional item, sorted by the item's price.
    OptionalPriceOrder,
    Models,
    Select,
    SelectItem,
    Pair,
    Sum,
    SumPinnedStock,
    GroupStock,
    StockTotals,
    StockTotalsByBuyer,
    /// Group by the item's tag and optionally a field of item 2.
    GroupTags(Option<&'static str>),
    MaxTag,
    TiedPrices,
    ItemId,
    TiedCount,
    CountAfterBuyerStep,
    UnsortedCount,
    StockColumn,
    ComputedStock,
    SubtypeAmounts,
    NamedAmount,
    ItemPrice,
    ModelPrice,
    PinnedColumn,
    PinnedSum,
    BonusColumn,
    BonusSum,
    BonusOrder,
    BonusCondition,
    Related,
    ParentStock,
    NarrowedParent(&'static str),
    MixedStock,
    MinBalance,
    First,
    One,
    Count,
    Exists,
    Reduce,
    /// Every buyer's rows with the items, counted by a reduce grouped by
    /// the buyer; the count is written as the buyer's balance, a write
    /// after a reduce stage, and the statement counts the groups.
    Shelf,
    /// As `Shelf` without the write: a later step names the buyer with a
    /// balance over 150, and the statement counts the rows.
    RichGroups,
    /// Each item with its lowest tag: a reduce grouped by the item.
    LowestTag,
    /// The same reduce as a stage, its output written as the item's stock
    /// in an optional write, and the rows counted.
    LowestTagAsStock,
    /// A later step names the item again, and the statement counts.
    ItemsAgain,
    /// The items' stock summed: through the handle the first write read
    /// (`kept`), or a new one.
    StockSum {
        kept: bool,
    },
}
/// A `select` of the item, a `distinct`, or both, right after the
/// leading match; or every sale with the item as an optional column.
#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Selection {
    Rows,
    Distinct,
    Select,
    SelectDistinct,
    /// `select(sale, optional(item))`: each sale with the item where it is
    /// one of the sale's goods. The writes are of that item, under
    /// `optional(..)` when `optional_writes`, and spelled as a later step
    /// that names the item (`item.set(..)`) when `later_step`.
    GoodsOfEachSale {
        optional_writes: bool,
        later_step: bool,
    },
}
#[derive(serde::Serialize, Clone, Debug)]
pub struct Case {
    pub name: String,
    pub ops: Vec<Op>,
    pub a: Pin,
    pub b: Pin,
    pub filter: Option<i64>,
    pub window: Window,
    pub end: End,
    pub selection: Selection,
}

pub fn cases(n: usize) -> Vec<Case> {
    use End::*;
    use Pin::*;
    use Window::*;
    struct Witness(
        &'static str,
        &'static [Op],
        (Pin, Pin),
        Option<i64>,
        Window,
        End,
    );
    // Name, writes, item/buyer pins, filter floor, window, answer.
    #[rustfmt::skip]
    let named = [
        Witness("p4", &[Set(Increment), Insert(Literal)], (All, All), Option::None, None, Models),
        Witness("purchase", &[Set(Decrement), Charge, Purchase], (Key, Key), Option::None, None, First),
        // Claim: the two buyers' rows each put a note of 70, and a put does
        // not see what its own stage put for an earlier row, so two notes
        // are inserted; the named-note of 70 is a subtype, which the exact
        // put does not match. Fails if the put matches the named-note or
        // the first row's note (one note, or none).
        Witness("B1", &[PutExact(Literal)], (All, All), Some(0), None, Models),
        // The same two rows match the stored named-note with an ordinary put.
        Witness("B1-inclusive", &[Put(Literal)], (All, All), Some(0), None, Models),
        Witness("B1-inclusive-count", &[Put(Literal)], (All, All), Some(0), None, Count),
        Witness("B2", &[Set(Literal)], (Key, All), Option::None, After, One),
        Witness("B2-keyed-select", &[Link], (All, All), Option::None, None, Select),
        Witness("B1-count", &[PutExact(Literal)], (All, All), Some(0), None, Count),
        Witness("pair-of-models", &[Insert(Own)], (All, All), Option::None, None, Pair),
        Witness("later-step-pin-misses", &[Set(Literal)], (All, Missing), Option::None, None, CountAfterBuyerStep),
        Witness("empty-filter", &[Insert(Literal)], (All, All), Some(500), None, Count),
        Witness("S1-one", &[Insert(Literal)], (All, All), Option::None, None, One),
        Witness("S1-first", &[Insert(Literal)], (All, All), Option::None, None, First),
        Witness("S1-after", &[Insert(Own)], (All, All), Option::None, After, Models),
        Witness("S1-after-written-operand", &[Insert(Own)], (All, All), Option::None, AfterInput, Models),
        Witness("S4", &[Set(Multi)], (Key, All), Option::None, None, Models),
        Witness("S6", &[Insert(Both)], (Key, All), Option::None, None, SelectItem),
        // Claim: items 1 and 2 both cost 4; each row puts a note of 4 and
        // neither sees the other's, so two notes and two rows. Fails if
        // the rows are deduplicated on the value or the put sees the
        // earlier row's note (one note).
        Witness("put-equal-values", &[Put(Own)], (All, All), Option::None, None, Count),
        // Claim: two gate buyers by items 1 and 2 put each item's sale
        // (ticket 10 + its id) in two rows; neither sees the other's, so
        // ticket 11 is inserted twice and breaks its key: the statement
        // fails and writes nothing. Fails if the put runs once per
        // distinct players or sees its stage's earlier insert.
        Witness("put-players", &[PutSale], (All, Key), Some(0), None, Models),
        // Claim: a put of the buyers' balances matches the seeded note of
        // 200 for buyer 2 and inserts a note of 100 for buyer 1. Fails if
        // a matching put inserts.
        Witness("put-existing", &[Put(Other)], (All, All), Option::None, None, Models),
        // Claim: sale 0 links buyer 1 and both items; putting it again for
        // each item matches it although it has another goods player, so
        // both rows bind sale 0 and nothing is inserted. Fails if the put
        // matches only a sale with exactly its players (a second ticket 0
        // breaks the key).
        Witness("put-extra-player", &[PutSeededSale], (All, Key), Option::None, None, Models),
        // Claim: two notes of 4 are inserted, then each row's put of 4
        // matches both and binds each, one row apiece: four rows and no
        // third note. Fails if a put binds only one match.
        Witness("put-matches-two", &[Insert(Own), Put(Own)], (All, All), Option::None, None, Count),
        // Claim: item 1 meets both buyers, so a `set` of its stock to the
        // buyer's balance runs twice; TypeDB keeps the last row's, and the
        // rows' order is not fixed: 100 or 200, and the library reports
        // `lint_set_values`. Fails if the stock is another value or the
        // lint is missing.
        Witness("stock-from-either-buyer", &[Set(Other)], (Key, All), Option::None, None, Models),
        Witness("joined-set-pinned", &[Set(Other)], (All, Key), Option::None, None, Models),
        Witness("different-unpinned-reads", &[Insert(Own), Insert(Other)], (All, All), Option::None, None, Count),
        Witness("literal-before-unpinned", &[Insert(Literal), Set(Own)], (All, All), Option::None, None, Count),
        Witness("between", &[Set(Literal), Set(Literal)], (All, All), Option::None, Between, Count),
        Witness("after-clear", &[Clear, Set(Literal)], (All, All), Option::None, None, Models),
        Witness("after-unlink", &[Unlink, Set(Literal)], (All, All), Option::None, None, Count),
        Witness("after-put", &[Put(Literal), Insert(Literal)], (All, All), Option::None, None, Count),
        Witness("before-put", &[Set(Literal), Put(Literal)], (Key, All), Option::None, None, Count),
        Witness("three-plus-clear", &[Set(Literal), Insert(Own), Link, Clear], (All, All), Option::None, None, Count),
        Witness("unbounded-writer-keyed-reader", &[Set(Literal), CopyStockToPrice], (All, All), Option::None, None, Count),
        Witness("unbounded-writer-keyed-sum", &[Set(Literal)], (All, All), Option::None, None, SumPinnedStock),
        Witness("distinct-item-keys", &[Set(Literal), CopyStockToPrice], (Key, All), Option::None, None, Count),
        Witness("distinct-item-keys-sum", &[Set(Literal)], (Key, All), Option::None, None, SumPinnedStock),
        Witness("different-field", &[Set(Literal), CopyIdToPrice], (All, All), Option::None, None, Count),
        Witness("unrelated-stock-owners", &[Set(Literal), CopyStockToBalance], (All, Key), Option::None, None, Count),
        Witness("deleted-owner-answer", &[Delete], (Key, All), Option::None, None, Sum),
        Witness("write-group-optional", &[SetBuyerBalance], (All, All), Option::None, None, GroupStock),
        Witness("condition-after-write", &[Set(Literal), ConditionalPrice], (Key, All), Option::None, None, Count),
        // Two buyers by two priced items are four rows; the charge leaves
        // them, the delete drops the items, and the match that reads the
        // balance for the note sees each buyer's rows once: two notes.
        Witness("match-after-delete-sees-each-row-once", &[Charge, Delete, Insert(Other)], (All, All), Option::None, None, Count),
        // The three items are deleted and a later step names them again
        // (with a condition) before the count: matched afresh, none is
        // left, so 0, as for the rows; counting the delete's rows instead
        // gives 3.
        Witness("delete-name-again-count", &[Delete], (All, All), Option::None, None, BonusCondition),
        // Item 1's stock (10) is raised to 11; the buyer's balance takes
        // the same `Value` the raise read, so 10, not 11.
        Witness("value-kept-across-a-write", &[Set(Increment), BalanceFromReadStock], (Key, Key), Option::None, None, Count),
        // Item 3 has no price; it is read in the optional column's `try`,
        // so its rows stay: two buyers by three items.
        Witness("sort-key-of-an-optional-column", &[], (All, All), Option::None, None, OptionalPriceOrder),
        Witness("multi-write-nullable-set", &[SetBuyerBalance, IncrementBuyerStock { require_stock: false }], (All, All), Option::None, None, Count),
        Witness("multi-write-stock-required", &[SetBuyerBalance, IncrementBuyerStock { require_stock: true }], (All, All), Option::None, None, Count),
        Witness("unguarded-insert-beside-set", &[Set(Literal), Insert(Own)], (All, All), Option::None, None, Count),
        Witness("unguarded-window-put", &[Put(Own)], (All, All), Option::None, Before, Count),
        Witness("guarded-window-insert", &[Insert(Own)], (All, All), Some(0), Before, Count),
        Witness("nullable-write-input", &[CopyBuyerStock], (All, All), Option::None, None, Count),
        Witness("write-reduce-optional", &[SetBuyerBalance], (All, All), Option::None, None, StockTotals),
        Witness("multi-reducer-input", &[], (All, All), Option::None, None, MaxTag),
        Witness("multi-group-window", &[], (All, All), Option::None, None, GroupTags(Option::None)),
        Witness("two-multi-group-fields", &[], (All, All), Option::None, None, GroupTags(Some("tag"))),
        Witness("tie-model", &[], (All, All), Option::None, Price, Models),
        Witness("tie-value", &[], (All, All), Option::None, Price, ItemId),
        Witness("tie-reduce", &[], (All, All), Option::None, Price, Sum),
        Witness("tie-write", &[Set(Literal)], (All, All), Option::None, Price, Count),
        Witness("sort-ties", &[], (All, All), Option::None, None, TiedCount),
        Witness("shelf", &[], (All, All), Option::None, None, Shelf),
        Witness("shelf-pinned-item", &[], (Key, All), Option::None, None, Shelf),
        Witness("descending-tie-multiple-terms", &[], (All, All), Option::None, None, TiedPrices),
        Witness("unsorted-window", &[], (All, All), Option::None, None, UnsortedCount),
        Witness("subtype-reduce", &[], (All, All), Option::None, None, SubtypeAmounts),
        Witness("string-key-reduce", &[], (All, All), Option::None, None, NamedAmount),
        Witness("independent-iid-pins", &[Set(Literal)], (Iid, Iid), Option::None, None, CountAfterBuyerStep),
        Witness("two-iid-pins", &[Charge], (Iid, Iid), Option::None, None, Count),
        Witness("clear-then-read", &[Clear], (Key, All), Option::None, None, SumPinnedStock),
        Witness("clear-then-read-same-owner", &[Clear], (All, All), Option::None, None, SumPinnedStock),
        Witness("optional-only", &[], (All, All), Option::None, None, OptionalModel),
        Witness("optional-only-pin", &[], (All, Key), Option::None, None, OptionalModel),
        Witness("selected-optional-stock", &[], (All, All), Option::None, None, StockColumn),
        Witness("nullable-computed-reducer", &[], (All, All), Option::None, None, ComputedStock),
        // Claim: a lookup on price, which is no key, matches both items of
        // price 4 and sets both, as TypeDB runs `match $item isa item, has
        // price == 4; update $item has stock == 70;` on 3.16. Fails if the
        // lookup is refused or answers one item.
        Witness("non-key", &[Set(Literal)], (NonKey, All), Option::None, None, Models),
        // Claim: the item window keeps item 2, and the later step's match
        // of the buyers joins that one row: 2. Fails if the window is
        // applied after the buyers join (1) or not at all (6).
        Witness("buyers-after-the-item-window", &[], (All, All), Option::None, Before, CountAfterBuyerStep),
        // Claim: a reduce grouped by the buyer leaves one row per buyer,
        // and the later step that names the buyer keeps that variable and
        // filters it: only buyer 2 has a balance over 150, so 1. Fails if
        // the later step matches the buyers afresh beside the groups (2)
        // or joins the reduce's input rows (3).
        Witness("rich-buyer-after-groups", &[], (All, All), Option::None, None, RichGroups),
        // Claim: a reduce grouped by the item answers each item with its
        // lowest tag, read in a `try`: item 1 has 6, item 2 8, and item 3,
        // with no tag, keeps its row with none (`match $i isa! item; try {
        // $i has tag $t; }; reduce $m = min($t) groupby $i;` on 3.16).
        // Fails if item 3 drops out or a group is not the item.
        Witness("lowest-tag-per-item", &[], (All, All), Option::None, None, LowestTag),
        // Claim: the same lowest tag, written as the item's stock in an
        // optional write: items 1 and 2 get stock 6 and 8; item 3 has no
        // lowest tag, so its write is skipped and its row goes on: 3 rows
        // (`... reduce $m = min($t) groupby $i; update if { isset $m; }
        // then { $i has stock == $m; }; reduce $c = count;` on 3.16).
        // Fails if item 3's row drops out (2) or its stock is written.
        Witness("lowest-tag-as-stock", &[], (All, All), Option::None, None, LowestTagAsStock),
        // Claim: the items with stock above zero (1 and 2) are deleted; a
        // later step names the item again, matched afresh with its own
        // condition, and item 3, with no stock, fails it: 0 (`match $i
        // isa! item, has stock $s; $s > 0; delete $i; match $i isa! item,
        // has stock $s2; $s2 > 0; reduce $c = count;` on 3.16; without the
        // condition in the later match, 2). Fails if the condition holds
        // only where the item was first matched (2).
        Witness("stocked-survivors", &[Delete], (Stocked, All), Option::None, None, ItemsAgain),
        // Claim: the raise reads each stock (10 and 20) and the sum reads
        // the same handle, bound before the write: 30. Fails if the sum
        // reads the written stock (32).
        Witness("stock-read-before-its-raise", &[Set(Increment)], (All, All), Option::None, None, StockSum { kept: true }),
        // Claim: a new handle on the stock, first read after the raise,
        // reads the written stock: 11 + 21 = 32. Fails if it reads the
        // stock bound before the write (30).
        Witness("stock-read-after-its-raise", &[Set(Increment)], (All, All), Option::None, None, StockSum { kept: false }),
        // Claim: the three deleted items' rows each put a note of 71; a put
        // does not see what its stage put for an earlier row, so three
        // notes (`match $i isa! item; delete $i; put $n isa! note, has
        // amount == 71; reduce $c = count;` is 3 on 3.16). Fails if the
        // rows that lost their item are merged or the put sees its own
        // stage (one note).
        Witness("put-after-delete", &[Delete, Put(Literal)], (All, All), Option::None, None, Count),
        // Claim: the clear removes every stock; the raise after it reads
        // the stock afresh, finds none and writes nothing: 0 rows, the
        // stocks stay cleared. Fails if the raise reads the stock bound
        // before the clear (rows 2, stocks 11 and 21).
        Witness("raise-after-clear", &[Clear, Set(Increment)], (All, All), Option::None, None, Count),
    ];
    // Witnesses with a `select` or `distinct` after the leading match.
    #[rustfmt::skip]
    let selected = [
        // Claim: items 1 and 2 each pass two gate buyers, so each is in
        // two rows: each row reads the price and inserts a note of 4, four
        // notes, and the count is 4. TypeDB's rows are a bag. Fails if the
        // rows are deduplicated on the item (2).
        (Selection::Rows, Witness("repeated-rows", &[Insert(Own)], (All, All), Some(0), None, Count)),
        // Claim: the same after `select $item; distinct;`: one row per
        // item, two notes, a count of 2. Fails if the gate buyers' rows
        // stay (4).
        (Selection::SelectDistinct, Witness("repeated-rows-distinct", &[Insert(Own)], (All, All), Some(0), None, Count)),
        // Claim: of the four sales only sale 0 has item 1 among its goods;
        // a plain write of the optional item is refused, as TypeDB refuses
        // `match $s isa! sale; try { $i isa! item, has item-id 1; $s links
        // (goods: $i); }; update $i has stock 70;` (`REP252` on 3.16).
        // Fails if the library writes it, or matches the item again and
        // drops the sales without it.
        (Selection::GoodsOfEachSale { optional_writes: false, later_step: false }, Witness("restock-each-sales-item", &[Set(Literal)], (Key, Key), Option::None, None, Count)),
        // Claim: under `optional(..)` the set runs in sale 0's row only and
        // every row stays: 4, item 1's stock 70 (`update if { isset $i; }
        // then { $i has stock 70; };` on 3.16). Fails if the sales without
        // the item drop out (1) or another item is written.
        (Selection::GoodsOfEachSale { optional_writes: true, later_step: false }, Witness("restock-each-sales-item-optionally", &[Set(Literal)], (Key, Key), Option::None, None, Count)),
        // Claim: a sale 10 + ticket is inserted for buyer 1 in every row,
        // and item 1 is attached after the insert where present: sale 10
        // with item 1, sales 11 to 13 without goods, 4 rows (`insert $n isa
        // sale, has ticket == $v, links (buyer: $b); if { isset $i; } then
        // { $n links (goods: $i); };` on 3.16). Fails if a row without the
        // item inserts no sale, or the insert is refused.
        (Selection::GoodsOfEachSale { optional_writes: true, later_step: false }, Witness("reorder-each-sales-item-optionally", &[Reorder], (Key, Key), Option::None, None, Count)),
        // Claim: a raise of the optional item's stock reads the item again
        // inside its optional write, which TypeQL cannot write: `update if {
        // isset $i; $i has stock $st; } then { .. };` is `TQL0` on 3.16, and
        // a later `match $i has stock $st;` keeps only the rows with the
        // item (1, not 4). The library refuses it and names the spelling
        // that reads the stock in the column. Fails if the library builds
        // it.
        (Selection::GoodsOfEachSale { optional_writes: true, later_step: false }, Witness("raise-each-sales-item-optionally", &[Set(Increment)], (Key, Key), Option::None, None, Count)),
    ];
    let mut cases: Vec<_> = named
        .into_iter()
        .map(|w| (Selection::Rows, w))
        .chain(selected)
        .map(
            |(selection, Witness(name, ops, (a, b), filter, window, end))| Case {
                name: name.into(),
                ops: ops.to_vec(),
                a,
                b,
                filter,
                window,
                end,
                selection,
            },
        )
        .collect();

    for (window, end) in [
        (BuyerStock, Count),
        (BuyerStock, Reduce),
        (BuyerStock, Sum),
        (BuyerStock, GroupStock),
        (BuyerStock, StockTotals),
        (BuyerStock, StockTotalsByBuyer),
        (None, StockTotals),
        (None, StockTotalsByBuyer),
    ] {
        cases.push(Case {
            name: if window == BuyerStock {
                format!("nullable-buyer-stock/{end:?}")
            } else {
                format!("buyer-stock/{end:?}")
            },
            ops: vec![],
            a: All,
            b: All,
            filter: Option::None,
            window,
            end,
            selection: Selection::Rows,
        });
    }

    // A family varies only dimensions used by its generated statement.
    let mut family = |name, ops: Vec<Op>, a, filter, window, end| {
        cases.push(Case {
            name: format!("{name}/{ops:?}/{a:?}/{filter:?}/{window:?}/{end:?}"),
            ops,
            a,
            b: All,
            filter,
            window,
            end,
            selection: Selection::Rows,
        })
    };
    for op in [
        StockWithEitherGuard,
        StockWithNegatedGuard,
        StockFromAbstractBalance,
    ] {
        for end in [Count, Models] {
            family("stock-write", vec![op], All, Option::None, None, end);
        }
    }
    for window in [None, BuyerStock] {
        for end in [
            NarrowedParent("stock"),
            NarrowedParent("price"),
            MixedStock,
            MinBalance,
        ] {
            family("stock-read", vec![], All, Option::None, window, end);
        }
    }
    for op in [Set(Literal), Delete] {
        for end in [Models, Reduce, Sum] {
            family(
                "sorted-write",
                vec![op],
                All,
                Option::None,
                LimitAfterSortBeforeWrite,
                end,
            );
        }
    }
    for pin in [All, Key, Missing] {
        for window in [None, Before] {
            for (group, end) in [
                ("missing-fields", ItemPrice),
                ("missing-answer-pin", PinnedColumn),
                ("missing-answer-pin", PinnedSum),
                ("model-and-value", ModelPrice),
                ("relation-field", Related),
                ("function", BonusColumn),
                ("function", BonusSum),
            ] {
                family(group, vec![], pin, Option::None, window, end);
            }
        }
        family("function", vec![], pin, Option::None, None, BonusOrder);
        for end in [BonusColumn, BonusSum, BonusOrder, BonusCondition] {
            family(
                "writing-function",
                vec![Set(Literal)],
                pin,
                Option::None,
                None,
                end,
            );
        }
        for end in [ItemPrice, Models, Count, Select] {
            family("delete-answer", vec![Delete], pin, Option::None, None, end);
        }
        for guarded in [Option::None, Some(0)] {
            for write in [Insert(Own), Put(Own)] {
                family(
                    "nullable-beside-write",
                    vec![Set(Literal), write],
                    pin,
                    guarded,
                    None,
                    Count,
                );
            }
            for write in [Set(Own), Insert(Own), Put(Own)] {
                family(
                    "window-write-input",
                    vec![write],
                    pin,
                    guarded,
                    Before,
                    Count,
                );
            }
        }
    }
    for end in [Models, Count, Reduce] {
        family(
            "missing-step-pin",
            vec![Set(Literal)],
            Missing,
            Option::None,
            None,
            end,
        );
    }
    for window in [None, BuyerStock] {
        family(
            "abstract-parent",
            vec![],
            All,
            Option::None,
            window,
            ParentStock,
        );
    }
    // A later step's match of the buyers after a window, a write or both.
    for ops in [
        vec![],
        vec![Set(Literal)],
        vec![Insert(Literal)],
        vec![Delete],
    ] {
        for window in [None, Before] {
            if !ops.is_empty() || window != None {
                let end = CountAfterBuyerStep;
                family("match-after", ops.clone(), All, Option::None, window, end);
            }
        }
    }
    // A `select` of the item, a `distinct`, or both, over the gate rows,
    // which repeat each item.
    for op in [Insert(Literal), Insert(Own), Set(Literal)] {
        for selection in [
            Selection::Rows,
            Selection::Distinct,
            Selection::Select,
            Selection::SelectDistinct,
        ] {
            for end in [Count, Models] {
                cases.push(Case {
                    name: format!("selected-rows/{op:?}/{selection:?}/{end:?}"),
                    ops: vec![op],
                    a: All,
                    b: All,
                    filter: Some(0),
                    window: None,
                    end,
                    selection,
                });
            }
        }
    }

    // Each write of the optional item of every sale, plain and under
    // `optional(..)`, on the rows and as a later step naming the item: the
    // two spellings write the item as it is bound, so the oracle is the
    // same for both.
    for (optional_writes, later_step) in
        [(false, false), (true, false), (false, true), (true, true)]
    {
        for op in [
            Set(Literal),
            Clear,
            Delete,
            DropGoods,
            Reorder,
            Set(Increment),
            ConditionalPrice,
        ] {
            cases.push(Case {
                name: format!(
                    "goods-of-each-sale/{op:?}/optional={optional_writes}/later-step={later_step}"
                ),
                ops: vec![op],
                a: Key,
                b: Key,
                filter: Option::None,
                window: None,
                end: Count,
                selection: Selection::GoodsOfEachSale {
                    optional_writes,
                    later_step,
                },
            });
        }
    }

    fn grow(cases: &mut Vec<Case>, ops: &mut Vec<Op>, budget: usize) {
        let mut choices = vec![Delete, Link, Clear, Unlink, Set(Increment)];
        // A put ends the writes; before it, any write.
        for read in [Literal, Own, Other, Multi] {
            choices.extend([Set(read), Insert(read), Put(read)]);
        }
        for op in choices {
            let cost = 1 + usize::from(matches!(op, Set(r)|Insert(r)|Put(r) if r != Literal));
            if cost > budget || (ops.len() == 3 && !matches!(op, Clear | Unlink)) {
                continue;
            }
            // Only insert(literal/other) can follow deletion of the item.
            if ops.contains(&Delete) && !matches!(op, Insert(Literal | Other)) {
                continue;
            }
            // A clear and a later delete of the item share one delete stage,
            // which a snapshot of the deleted item cannot follow.
            if op == Delete && ops.contains(&Clear) {
                continue;
            }
            ops.push(op);
            decorate(cases, ops, budget - cost);
            if ops.len() < 4 && !matches!(op, Put(_) | Unlink) {
                grow(cases, ops, budget - cost);
            }
            ops.pop();
        }
    }
    fn decorate(cases: &mut Vec<Case>, ops: &[Op], remaining: usize) {
        let item = ops
            .iter()
            .any(|op| !matches!(op, Insert(Literal | Other) | Put(Literal | Other)));
        let buyer = ops
            .iter()
            .any(|op| matches!(op, Set(Other) | Insert(Other) | Put(Other)));
        for a in [All, Key, Iid] {
            for b in [All, Key, Iid] {
                if (!item && a != All) || (!buyer && b != All) {
                    continue;
                }
                for filter in [false, true] {
                    for window in [None, Before, After] {
                        // The pre-window sorts the item, which must be in scope.
                        if window == Before && !item {
                            continue;
                        }
                        for end in [Models, Select, Pair, First, One, Count, Exists, Reduce, Sum] {
                            if end == Pair
                                && !matches!(
                                    ops.last(),
                                    Some(Insert(Own | Multi) | Put(Own | Multi) | Link | Unlink)
                                )
                            {
                                continue;
                            }
                            let cost = [a != All, b != All, filter, window != None, end != Models]
                                .into_iter()
                                .filter(|v| *v)
                                .count();
                            if cost > remaining {
                                continue;
                            }
                            cases.push(Case {
                                name: format!(
                                    "{ops:?}/{a:?}/{b:?}/f{}/{window:?}/{end:?}",
                                    u8::from(filter)
                                ),
                                ops: ops.to_vec(),
                                a,
                                b,
                                filter: filter.then_some(0),
                                window,
                                end,
                                selection: Selection::Rows,
                            });
                        }
                    }
                }
            }
        }
    }
    grow(&mut cases, &mut Vec::new(), n);
    // A named witness keeps its name when the grammar reaches it at a
    // larger bound. Report and run each syntax tree once.
    let mut seen = std::collections::HashSet::new();
    cases.retain(|c| {
        seen.insert((
            c.ops.clone(),
            c.a,
            c.b,
            c.filter,
            c.window,
            c.end,
            c.selection,
        ))
    });
    cases
}
